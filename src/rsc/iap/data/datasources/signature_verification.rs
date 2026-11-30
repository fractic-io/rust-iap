use std::time::Duration;

use base64::{prelude::BASE64_STANDARD, Engine as _};
use fractic_server_error::{CriticalError, ServerError};
use jsonwebtoken::decode_header;
use jwtk::{jwk::RemoteJwksVerifier, OneOrMany};
use once_cell::sync::Lazy;
use openssl::{
    error::ErrorStack,
    stack::Stack,
    x509::{
        store::{X509Store, X509StoreBuilder},
        X509StoreContext, X509,
    },
};
use serde::de::DeserializeOwned;
use x509_parser::parse_x509_certificate;

use crate::internal::{
    cfg::{APPLE_OID_RECEIPT_SIGNING_LEAF, APPLE_OID_WWDR_INTERMEDIATE, GOOGLE_JWK_URL},
    rsc::iap::domain::repositories::iap_repository::{
        InvalidAppleSignature, InvalidGoogleSignature, InvalidJws,
    },
};

static APPLE_TRUST_STORE: Lazy<Result<X509Store, ErrorStack>> = Lazy::new(|| {
    trust_store(include_bytes!(
        "../../../../../res/trust/AppleRootCA-G3.cer"
    ))
});

static GOOGLE_JWK_VERIFIER: Lazy<RemoteJwksVerifier> = Lazy::new(|| {
    RemoteJwksVerifier::new(GOOGLE_JWK_URL.to_owned(), None, Duration::from_secs(300))
});

/// Validates that the jws is signed by Apple, and returns the payload parsed as
/// type T from JSON.
pub(crate) async fn validate_and_parse_apple_jws<T: DeserializeOwned>(
    jws: &str,
    expected_aud: &str,
) -> Result<T, ServerError> {
    let trust_store = APPLE_TRUST_STORE
        .as_ref()
        .map_err(|e| CriticalError::with_debug("failed to build Apple trust store", e))?;
    validate_and_parse_jws(jws, expected_aud, trust_store)
}

/// Validates that the jwt is signed by Google.
pub(crate) async fn validate_google_header(
    authentication_header: &str,
    expected_aud: &str,
) -> Result<(), ServerError> {
    let token = authentication_header.trim_start_matches("Bearer ").trim();
    let result = GOOGLE_JWK_VERIFIER
        .verify::<serde_json::Map<String, serde_json::Value>>(token)
        .await
        .map_err(|e| InvalidGoogleSignature::with_debug("token", &e))?;
    let valid_aud = match result.claims().aud {
        OneOrMany::One(ref aud) => aud == expected_aud,
        OneOrMany::Vec(ref auds) => auds.iter().any(|aud| aud == expected_aud),
    };
    if !valid_aud {
        return Err(InvalidGoogleSignature::with_debug(
            "audience",
            &result.claims(),
        ));
    }
    Ok(())
}

// Internal: Apple JWS.
// ----------------------------------------------------------------------------

/// A store that trusts the one given root certificate (DER).
fn trust_store(root_der: &[u8]) -> Result<X509Store, ErrorStack> {
    let mut store_builder = X509StoreBuilder::new()?;
    store_builder.add_cert(X509::from_der(root_der)?)?;
    Ok(store_builder.build())
}

/// Validates that the jws is signed by an App Store signing certificate that
/// chains to the root in `trust_store`, and returns the payload parsed as type
/// T from JSON.
fn validate_and_parse_jws<T: DeserializeOwned>(
    jws: &str,
    expected_aud: &str,
    trust_store: &X509Store,
) -> Result<T, ServerError> {
    // Parse x5c cert chain from JWS header.
    let header =
        decode_header(jws).map_err(|e| InvalidJws::with_debug("failed to parse JWS header", &e))?;
    let x5c_chain = header
        .x5c
        .ok_or_else(|| InvalidJws::new("missing x5c field in JWS header"))?;
    let certs = x5c_chain
        .into_iter()
        .map(|x5c| {
            X509::from_der(&BASE64_STANDARD.decode(x5c.as_bytes()).map_err(|e| {
                InvalidAppleSignature::with_debug("failed to base64 decode x5c certs", &e)
            })?)
            .map_err(|e| InvalidAppleSignature::with_debug("failed to decode x5c certs", &e))
        })
        .collect::<Result<Vec<_>, _>>()?;

    // The chain is always leaf, intermediate, root. Only certificates issued
    // for App Store signing carry these extensions, so that no other
    // certificate under the same root can sign a payload.
    let [leaf_cert, intermediate_cert, root_cert] = <[X509; 3]>::try_from(certs)
        .map_err(|_| InvalidAppleSignature::new("x5c chain is not three certificates"))?;
    if !has_extension(&leaf_cert, APPLE_OID_RECEIPT_SIGNING_LEAF)? {
        return Err(InvalidAppleSignature::new(
            "leaf cert is not an App Store receipt signing cert",
        ));
    }
    if !has_extension(&intermediate_cert, APPLE_OID_WWDR_INTERMEDIATE)? {
        return Err(InvalidAppleSignature::new(
            "intermediate cert is not an Apple WWDR intermediate",
        ));
    }

    // Validate certificate chain.
    let mut chain =
        Stack::new().map_err(|e| CriticalError::with_debug("failed to create X509 stack", &e))?;
    for cert in [intermediate_cert, root_cert] {
        chain
            .push(cert)
            .map_err(|e| CriticalError::with_debug("failed to push cert to X509 stack", &e))?;
    }
    let mut cxt = X509StoreContext::new()
        .map_err(|e| CriticalError::with_debug("failed to create X509 store context", &e))?;
    let valid = cxt
        .init(trust_store, &leaf_cert, &chain, |cxt| cxt.verify_cert())
        .map_err(|e| InvalidAppleSignature::with_debug("failed to validate x5c chain", &e))?;
    if !valid {
        return Err(InvalidAppleSignature::new("invalid x5c chain"));
    }

    // Calculate public key used to sign JWS.
    let public_key = leaf_cert.public_key().map_err(|e| {
        InvalidAppleSignature::with_debug("couldn't get public key from leaf cert", &e)
    })?;
    let public_key_pem = public_key
        .public_key_to_pem()
        .map_err(|e| InvalidAppleSignature::with_debug("couldn't convert public key to PEM", &e))?;

    // Verify JWS signature.
    let decoding_key = jsonwebtoken::DecodingKey::from_ec_pem(&public_key_pem)
        .map_err(|e| InvalidAppleSignature::with_debug("failed to create decoding key", &e))?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::ES256);
    validation.required_spec_claims = Default::default();
    validation.set_audience(&[expected_aud]);
    let payload = jsonwebtoken::decode::<serde_json::Value>(jws, &decoding_key, &validation)
        .map_err(|e| InvalidAppleSignature::with_debug("failed to verify JWS signature", &e))?;

    // Parse payload.
    //
    // Since this is a JWT library, it expects the data to be JWT 'claims'.
    // However in our case, that's actually our JWS data.
    serde_json::from_value(payload.claims)
        .map_err(|e| InvalidJws::with_debug("failed to parse JWS payload", &e))
}

fn has_extension(cert: &X509, oid: &str) -> Result<bool, ServerError> {
    let der = cert
        .to_der()
        .map_err(|e| InvalidAppleSignature::with_debug("failed to encode x5c cert", &e))?;
    let (_, parsed) = parse_x509_certificate(&der)
        .map_err(|e| InvalidAppleSignature::with_debug("failed to parse x5c cert", &e))?;
    Ok(parsed
        .extensions()
        .iter()
        .any(|extension| extension.oid.to_id_string() == oid))
}

// Tests.
// ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use jsonwebtoken::{Algorithm, EncodingKey, Header};
    use openssl::{
        asn1::{Asn1Object, Asn1OctetString, Asn1Time},
        bn::BigNum,
        ec::{EcGroup, EcKey},
        hash::MessageDigest,
        nid::Nid,
        pkey::{PKey, Private},
        rsa::Rsa,
        x509::{extension::BasicConstraints, X509Builder, X509Extension, X509NameBuilder},
    };
    use serde_json::{json, Value};

    use super::*;

    struct Issuer<'a> {
        cert: &'a X509,
        key: &'a PKey<Private>,
    }

    fn ec_key(curve: Nid) -> PKey<Private> {
        let group = EcGroup::from_curve_name(curve).unwrap();
        PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
    }

    /// A certificate for `key`, signed by `issuer` (self-signed without one),
    /// carrying an empty extension for each of `oids`.
    fn cert(name: &str, key: &PKey<Private>, issuer: Option<Issuer>, oids: &[&str]) -> X509 {
        let mut subject = X509NameBuilder::new().unwrap();
        subject.append_entry_by_text("CN", name).unwrap();
        let subject = subject.build();
        let mut builder = X509Builder::new().unwrap();
        builder.set_version(2).unwrap();
        builder
            .set_serial_number(&BigNum::from_u32(1).unwrap().to_asn1_integer().unwrap())
            .unwrap();
        builder.set_subject_name(&subject).unwrap();
        builder
            .set_issuer_name(issuer.as_ref().map_or(&*subject, |i| i.cert.subject_name()))
            .unwrap();
        builder.set_pubkey(key).unwrap();
        builder
            .set_not_before(&Asn1Time::days_from_now(0).unwrap())
            .unwrap();
        builder
            .set_not_after(&Asn1Time::days_from_now(1).unwrap())
            .unwrap();
        builder
            .append_extension(BasicConstraints::new().critical().ca().build().unwrap())
            .unwrap();
        for oid in oids {
            builder
                .append_extension(
                    X509Extension::new_from_der(
                        &Asn1Object::from_str(oid).unwrap(),
                        false,
                        // DER NULL.
                        &Asn1OctetString::new_from_bytes(&[0x05, 0x00]).unwrap(),
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        builder
            .sign(issuer.map_or(key, |i| i.key), MessageDigest::sha256())
            .unwrap();
        builder.build()
    }

    fn jws(chain: &[&X509], leaf_key: &PKey<Private>) -> String {
        let mut header = Header::new(Algorithm::ES256);
        header.x5c = Some(
            chain
                .iter()
                .map(|cert| BASE64_STANDARD.encode(cert.to_der().unwrap()))
                .collect(),
        );
        jsonwebtoken::encode(
            &header,
            &json!({ "notificationType": "TEST" }),
            &EncodingKey::from_ec_pem(&leaf_key.private_key_to_pem_pkcs8().unwrap()).unwrap(),
        )
        .unwrap()
    }

    /// A root, an intermediate and a leaf that carry the given extensions, and
    /// a JWS signed by the leaf.
    struct Signed {
        root: X509,
        jws: String,
    }

    fn signed(root_key: PKey<Private>, intermediate_oids: &[&str], leaf_oids: &[&str]) -> Signed {
        let (intermediate_key, leaf_key) = (ec_key(Nid::SECP384R1), ec_key(Nid::X9_62_PRIME256V1));
        let root = cert("root", &root_key, None, &[]);
        let intermediate = cert(
            "intermediate",
            &intermediate_key,
            Some(Issuer {
                cert: &root,
                key: &root_key,
            }),
            intermediate_oids,
        );
        let leaf = cert(
            "leaf",
            &leaf_key,
            Some(Issuer {
                cert: &intermediate,
                key: &intermediate_key,
            }),
            leaf_oids,
        );
        Signed {
            jws: jws(&[&leaf, &intermediate, &root], &leaf_key),
            root,
        }
    }

    fn app_store_signed() -> Signed {
        signed(
            ec_key(Nid::SECP384R1),
            &[APPLE_OID_WWDR_INTERMEDIATE],
            &[APPLE_OID_RECEIPT_SIGNING_LEAF],
        )
    }

    fn validate(jws: &str, root: &X509) -> Result<Value, ServerError> {
        validate_and_parse_jws(jws, "aud", &trust_store(&root.to_der().unwrap()).unwrap())
    }

    #[test]
    fn accepts_a_chain_under_the_trusted_root() {
        let s = app_store_signed();
        assert_eq!(
            validate(&s.jws, &s.root).unwrap(),
            json!({ "notificationType": "TEST" })
        );
    }

    /// `APPLE_SIGNED_PAYLOAD` names a file holding a payload Apple signed,
    /// such as the `signedPayload` of a requested test notification.
    #[test]
    #[ignore = "needs a payload signed by Apple"]
    fn accepts_a_payload_signed_by_apple() {
        let jws = std::fs::read_to_string(std::env::var("APPLE_SIGNED_PAYLOAD").unwrap()).unwrap();
        let store = APPLE_TRUST_STORE.as_ref().unwrap();
        let payload: Value = validate_and_parse_jws(jws.trim(), "aud", store).unwrap();
        assert!(payload.get("notificationType").is_some());
    }

    #[test]
    fn rejects_a_chain_under_another_root() {
        let (s, other) = (app_store_signed(), app_store_signed());
        assert!(validate(&s.jws, &other.root).is_err());
    }

    /// The chain a forger could build under Apple's RSA root, if that root's
    /// key were recovered, must not pass the embedded trust store.
    #[test]
    fn embedded_store_trusts_no_rsa_root() {
        let rsa_root = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
        let s = signed(
            rsa_root,
            &[APPLE_OID_WWDR_INTERMEDIATE],
            &[APPLE_OID_RECEIPT_SIGNING_LEAF],
        );
        // Valid under its own root, so only the trust decision rejects it.
        assert!(validate(&s.jws, &s.root).is_ok());
        let store = APPLE_TRUST_STORE.as_ref().unwrap();
        assert!(validate_and_parse_jws::<Value>(&s.jws, "aud", store).is_err());
        let roots = store.all_certificates();
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].public_key().unwrap().id(), openssl::pkey::Id::EC);
    }

    #[test]
    fn rejects_a_leaf_without_the_receipt_signing_extension() {
        let s = signed(ec_key(Nid::SECP384R1), &[APPLE_OID_WWDR_INTERMEDIATE], &[]);
        assert!(validate(&s.jws, &s.root).is_err());
    }

    #[test]
    fn rejects_an_intermediate_without_the_wwdr_extension() {
        let s = signed(
            ec_key(Nid::SECP384R1),
            &[],
            &[APPLE_OID_RECEIPT_SIGNING_LEAF],
        );
        assert!(validate(&s.jws, &s.root).is_err());
    }

    #[test]
    fn rejects_a_chain_that_is_not_three_certificates() {
        let (root_key, leaf_key) = (ec_key(Nid::SECP384R1), ec_key(Nid::X9_62_PRIME256V1));
        let root = cert("root", &root_key, None, &[]);
        let leaf = cert(
            "leaf",
            &leaf_key,
            Some(Issuer {
                cert: &root,
                key: &root_key,
            }),
            &[APPLE_OID_RECEIPT_SIGNING_LEAF],
        );
        assert!(validate(&jws(&[&leaf, &root], &leaf_key), &root).is_err());
    }

    #[test]
    fn rejects_a_payload_signed_by_another_key() {
        let s = app_store_signed();
        let (header, _) = s.jws.split_once('.').unwrap();
        let other = app_store_signed();
        let (_, rest) = other.jws.split_once('.').unwrap();
        assert!(validate(&format!("{header}.{rest}"), &s.root).is_err());
    }
}
