use std::{
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

use async_trait::async_trait;
use aws_config::BehaviorVersion;
use aws_credential_types::{
    provider::{ProvideCredentials as _, SharedCredentialsProvider},
    Credentials,
};
use aws_sigv4::{
    http_request::{sign, SignableBody, SignableRequest, SigningSettings},
    sign::v4,
};
use chrono::{DateTime, TimeDelta, Utc};
use fractic_server_error::ServerError;
use serde::{de::DeserializeOwned, Serialize};

use crate::internal::{
    cfg::{GOOGLE_IAM_CREDENTIALS_URL, GOOGLE_PLAY_DEVELOPER_API_SCOPE, GOOGLE_STS_TOKEN_URL},
    rsc::iap::data::models::google_workload_identity::{
        aws_signed_request_model::{AwsSignedRequestHeader, AwsSignedRequestModel},
        generate_access_token_model::{
            GenerateAccessTokenRequestModel, GenerateAccessTokenResponseModel,
        },
        token_exchange_model::{TokenExchangeRequestModel, TokenExchangeResponseModel},
    },
    rsc::iap::domain::repositories::iap_repository::GoogleWorkloadIdentityError,
};

// Definitions.
// ----------------------------------------------------------------------------

/// A cached token is replaced once less than this is left of its lifetime, so
/// that a token handed out is still valid when the call that carries it
/// arrives.
const MIN_REMAINING_LIFETIME: TimeDelta = TimeDelta::minutes(5);

#[async_trait]
pub(crate) trait GoogleWorkloadIdentityDatasource: Send + Sync {
    /// An access token of the service account for the Google Play Developer
    /// API, obtained with the AWS identity the process runs as and no Google
    /// key:
    /// https://cloud.google.com/iam/docs/workload-identity-federation-with-other-clouds
    async fn access_token(&self) -> Result<String, ServerError>;
}

pub(crate) struct GoogleWorkloadIdentityDatasourceImpl {
    audience: String,
    service_account: String,
    aws_credentials: Option<SharedCredentialsProvider>,
    aws_region: Option<String>,
    sts_token_url: String,
    iam_credentials_url: String,
    cached: Mutex<Option<AccessToken>>,
}

#[derive(Clone)]
struct AccessToken {
    token: String,
    expire_time: DateTime<Utc>,
}

// Public interface.
// ----------------------------------------------------------------------------

#[async_trait]
impl GoogleWorkloadIdentityDatasource for GoogleWorkloadIdentityDatasourceImpl {
    async fn access_token(&self) -> Result<String, ServerError> {
        if let Some(cached) = self.cached() {
            return Ok(cached.token);
        }
        let signed_request = self.signed_caller_identity_request().await?;
        let federated_token = self.exchange(&signed_request).await?;
        let access_token = self.impersonate(&federated_token).await?;
        *self.cached.lock().unwrap_or_else(PoisonError::into_inner) = Some(access_token.clone());
        Ok(access_token.token)
    }
}

impl GoogleWorkloadIdentityDatasourceImpl {
    /// audience:
    ///   The full resource name of the workload identity pool provider that
    ///   trusts the AWS account
    ///   (`//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>`).
    /// service_account:
    ///   The email of the service account to act as. The provider's
    ///   identities need `roles/iam.workloadIdentityUser` on it.
    pub(crate) async fn new(audience: &str, service_account: &str) -> Self {
        let aws_config = aws_config::load_defaults(BehaviorVersion::latest()).await;
        Self {
            audience: audience.to_owned(),
            service_account: service_account.to_owned(),
            aws_credentials: aws_config.credentials_provider(),
            aws_region: aws_config.region().map(|region| region.to_string()),
            sts_token_url: GOOGLE_STS_TOKEN_URL.to_owned(),
            iam_credentials_url: GOOGLE_IAM_CREDENTIALS_URL.to_owned(),
            cached: Mutex::new(None),
        }
    }
}

// Internal: Token steps.
// ----------------------------------------------------------------------------

impl GoogleWorkloadIdentityDatasourceImpl {
    fn cached(&self) -> Option<AccessToken> {
        self.cached
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|cached| cached.expire_time - Utc::now() > MIN_REMAINING_LIFETIME)
    }

    async fn signed_caller_identity_request(&self) -> Result<AwsSignedRequestModel, ServerError> {
        let (Some(provider), Some(region)) = (&self.aws_credentials, &self.aws_region) else {
            return Err(GoogleWorkloadIdentityError::new(
                "AWS identity",
                "no AWS credentials or region in the environment",
            ));
        };
        let credentials = provider.provide_credentials().await.map_err(|e| {
            GoogleWorkloadIdentityError::with_debug(
                "AWS identity",
                "failed to load AWS credentials",
                &e,
            )
        })?;
        Self::sign_caller_identity_request(&credentials, region, &self.audience, SystemTime::now())
    }

    /// Signs the request with SigV4. The audience is signed along with it, so
    /// that the request is of no use at another provider.
    fn sign_caller_identity_request(
        credentials: &Credentials,
        region: &str,
        audience: &str,
        time: SystemTime,
    ) -> Result<AwsSignedRequestModel, ServerError> {
        let signing_err = |e: &dyn std::fmt::Debug| {
            GoogleWorkloadIdentityError::with_debug(
                "AWS identity",
                "failed to sign the GetCallerIdentity request",
                &e,
            )
        };
        let method = "POST";
        let host = format!("sts.{region}.amazonaws.com");
        let url = format!("https://{host}?Action=GetCallerIdentity&Version=2011-06-15");
        let headers = [
            ("host", host.as_str()),
            ("x-goog-cloud-target-resource", audience),
        ];

        let identity = credentials.clone().into();
        let signing_params = v4::SigningParams::builder()
            .identity(&identity)
            .region(region)
            .name("sts")
            .time(time)
            .settings(SigningSettings::default())
            .build()
            .map_err(|e| signing_err(&e))?
            .into();
        let signable_request =
            SignableRequest::new(method, &url, headers.into_iter(), SignableBody::Bytes(&[]))
                .map_err(|e| signing_err(&e))?;
        let (signing_instructions, _signature) = sign(signable_request, &signing_params)
            .map_err(|e| signing_err(&e))?
            .into_parts();

        Ok(AwsSignedRequestModel {
            url,
            method: method.to_owned(),
            headers: headers
                .into_iter()
                .chain(signing_instructions.headers())
                .map(|(key, value)| AwsSignedRequestHeader {
                    key: match key {
                        "authorization" => "Authorization",
                        other => other,
                    }
                    .to_owned(),
                    value: value.to_owned(),
                })
                .collect(),
        })
    }

    /// Exchanges the signed request for a token of the federated identity.
    async fn exchange(
        &self,
        signed_request: &AwsSignedRequestModel,
    ) -> Result<String, ServerError> {
        let step = "token exchange";
        let subject_token = signed_request.to_subject_token().map_err(|e| {
            GoogleWorkloadIdentityError::with_debug(step, "failed to encode the subject token", &e)
        })?;
        let response: TokenExchangeResponseModel = Self::post(
            step,
            &self.sts_token_url,
            None,
            &TokenExchangeRequestModel {
                grant_type: "urn:ietf:params:oauth:grant-type:token-exchange",
                audience: &self.audience,
                scope: "https://www.googleapis.com/auth/cloud-platform",
                requested_token_type: "urn:ietf:params:oauth:token-type:access_token",
                subject_token: &subject_token,
                subject_token_type: "urn:ietf:params:aws:token-type:aws4_request",
            },
        )
        .await?;
        Ok(response.access_token)
    }

    /// Has the federated identity act as the service account.
    async fn impersonate(&self, federated_token: &str) -> Result<AccessToken, ServerError> {
        let response: GenerateAccessTokenResponseModel = Self::post(
            "service account impersonation",
            &format!(
                "{}/projects/-/serviceAccounts/{}:generateAccessToken",
                self.iam_credentials_url, self.service_account
            ),
            Some(federated_token),
            &GenerateAccessTokenRequestModel {
                scope: [GOOGLE_PLAY_DEVELOPER_API_SCOPE],
            },
        )
        .await?;
        Ok(AccessToken {
            token: response.access_token,
            expire_time: response.expire_time,
        })
    }
}

// Helpers.
// ----------------------------------------------------------------------------

impl GoogleWorkloadIdentityDatasourceImpl {
    async fn post<T: DeserializeOwned>(
        step: &str,
        url: &str,
        bearer_token: Option<&str>,
        body: &(impl Serialize + Sync),
    ) -> Result<T, ServerError> {
        let mut request = reqwest::Client::new().post(url).json(body);
        if let Some(bearer_token) = bearer_token {
            request = request.bearer_auth(bearer_token);
        }
        let response = request.send().await.map_err(|e| {
            GoogleWorkloadIdentityError::with_debug(step, "callout failed to send", &e)
        })?;
        if !response.status().is_success() {
            return Err(GoogleWorkloadIdentityError::with_debug(
                step,
                &format!("callout returned with {} status code", response.status()),
                &response.text().await.unwrap_or_default(),
            ));
        }
        response.json().await.map_err(|e| {
            GoogleWorkloadIdentityError::with_debug(step, "failed to parse callout response", &e)
        })
    }
}

// Tests.
// ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use percent_encoding::percent_decode_str;
    use reqwest::header::CONTENT_LENGTH;
    use serde_json::{json, Value};
    use wiremock::{
        matchers::{body_json, body_partial_json, header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    use super::*;

    const AUDIENCE: &str = "//iam.googleapis.com/projects/123456789012/locations/global/workloadIdentityPools/example-pool/providers/example-provider";
    const SERVICE_ACCOUNT: &str = "play@example-project.iam.gserviceaccount.com";
    const REGION: &str = "ap-northeast-2";

    fn credentials() -> Credentials {
        Credentials::new(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            Some("SESSIONTOKENEXAMPLE".to_owned()),
            None,
            "test",
        )
    }

    fn datasource(google: &MockServer) -> GoogleWorkloadIdentityDatasourceImpl {
        GoogleWorkloadIdentityDatasourceImpl {
            audience: AUDIENCE.to_owned(),
            service_account: SERVICE_ACCOUNT.to_owned(),
            aws_credentials: Some(SharedCredentialsProvider::new(credentials())),
            aws_region: Some(REGION.to_owned()),
            sts_token_url: format!("{}/v1/token", google.uri()),
            iam_credentials_url: format!("{}/v1", google.uri()),
            cached: Mutex::new(None),
        }
    }

    fn token_exchange() -> Mock {
        Mock::given(method("POST"))
            .and(path("/v1/token"))
            .and(body_partial_json(json!({
                "grantType": "urn:ietf:params:oauth:grant-type:token-exchange",
                "audience": AUDIENCE,
                "scope": "https://www.googleapis.com/auth/cloud-platform",
                "requestedTokenType": "urn:ietf:params:oauth:token-type:access_token",
                "subjectTokenType": "urn:ietf:params:aws:token-type:aws4_request",
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "federated-token",
                "issued_token_type": "urn:ietf:params:oauth:token-type:access_token",
                "token_type": "Bearer",
                "expires_in": 3600,
            })))
    }

    fn impersonation(expires_in: TimeDelta) -> Mock {
        Mock::given(method("POST"))
            .and(path(format!(
                "/v1/projects/-/serviceAccounts/{SERVICE_ACCOUNT}:generateAccessToken"
            )))
            .and(header("authorization", "Bearer federated-token"))
            .and(body_json(json!({
                "scope": ["https://www.googleapis.com/auth/androidpublisher"],
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "accessToken": "play-token",
                "expireTime": (Utc::now() + expires_in).to_rfc3339(),
            })))
    }

    /// The headers of a signed request, by name.
    fn headers(signed_request: &Value) -> BTreeMap<String, String> {
        signed_request["headers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| {
                (
                    h["key"].as_str().unwrap().to_owned(),
                    h["value"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    /// The reference is `google.auth.aws.RequestSigner` of Google's Python
    /// client (google-auth 2.50.0) for the same credentials, region and time,
    /// with the audience header among the signed ones.
    #[test]
    fn signed_request_matches_googles_reference_client() {
        let time = DateTime::parse_from_rfc3339("2026-01-02T03:04:05Z").unwrap();
        let signed_request = GoogleWorkloadIdentityDatasourceImpl::sign_caller_identity_request(
            &credentials(),
            REGION,
            AUDIENCE,
            time.into(),
        )
        .unwrap();

        assert_eq!(
            serde_json::to_value(&signed_request).unwrap(),
            json!({
                "url": "https://sts.ap-northeast-2.amazonaws.com?Action=GetCallerIdentity&Version=2011-06-15",
                "method": "POST",
                "headers": [
                    {"key": "host", "value": "sts.ap-northeast-2.amazonaws.com"},
                    {"key": "x-goog-cloud-target-resource", "value": AUDIENCE},
                    {"key": "x-amz-date", "value": "20260102T030405Z"},
                    {"key": "Authorization", "value": "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20260102/ap-northeast-2/sts/aws4_request, SignedHeaders=host;x-amz-date;x-amz-security-token;x-goog-cloud-target-resource, Signature=bd1555a74bc357376821dc654ef414dd8a5608b16fc7786b1404a8c730d74c15"},
                    {"key": "x-amz-security-token", "value": "SESSIONTOKENEXAMPLE"},
                ],
            })
        );
    }

    #[tokio::test]
    async fn exchanges_the_signed_request_for_a_service_account_token() {
        let google = MockServer::start().await;
        token_exchange().expect(1).mount(&google).await;
        impersonation(TimeDelta::hours(1))
            .expect(1)
            .mount(&google)
            .await;

        let token = datasource(&google).access_token().await.unwrap();
        assert_eq!(token, "play-token");

        // The subject token is the URL-encoded JSON of a request signed for
        // this audience.
        let requests = google.received_requests().await.unwrap();
        let exchange: Value = serde_json::from_slice(&requests[0].body).unwrap();
        let subject_token = exchange["subjectToken"].as_str().unwrap();
        assert!(!subject_token.contains(['{', '"', ' ', '=']));
        let signed_request: Value =
            serde_json::from_str(&percent_decode_str(subject_token).decode_utf8().unwrap())
                .unwrap();
        assert_eq!(signed_request["method"], "POST");
        assert_eq!(
            signed_request["url"],
            "https://sts.ap-northeast-2.amazonaws.com?Action=GetCallerIdentity&Version=2011-06-15"
        );
        let headers = headers(&signed_request);
        assert_eq!(headers["x-goog-cloud-target-resource"], AUDIENCE);
        assert_eq!(headers["x-amz-security-token"], "SESSIONTOKENEXAMPLE");
        assert!(headers["Authorization"].contains(
            "SignedHeaders=host;x-amz-date;x-amz-security-token;x-goog-cloud-target-resource"
        ));
    }

    #[tokio::test]
    async fn reuses_a_token_until_shortly_before_it_expires() {
        let google = MockServer::start().await;
        token_exchange().expect(1).mount(&google).await;
        impersonation(TimeDelta::hours(1))
            .expect(1)
            .mount(&google)
            .await;

        let datasource = datasource(&google);
        assert_eq!(datasource.access_token().await.unwrap(), "play-token");
        assert_eq!(datasource.access_token().await.unwrap(), "play-token");
    }

    #[tokio::test]
    async fn replaces_a_token_that_is_about_to_expire() {
        let google = MockServer::start().await;
        token_exchange().expect(2).mount(&google).await;
        impersonation(MIN_REMAINING_LIFETIME - TimeDelta::seconds(30))
            .expect(2)
            .mount(&google)
            .await;

        let datasource = datasource(&google);
        datasource.access_token().await.unwrap();
        datasource.access_token().await.unwrap();
    }

    #[tokio::test]
    async fn reports_a_refused_token_exchange() {
        let google = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(json!({
                "error": "invalid_target",
                "error_description": "The target service indicated by the \"audience\" parameters is invalid.",
            })))
            .expect(1)
            .mount(&google)
            .await;
        impersonation(TimeDelta::hours(1))
            .expect(0)
            .mount(&google)
            .await;

        let error = datasource(&google).access_token().await.unwrap_err();
        assert!(
            error.to_string().contains("token exchange"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn reports_a_refused_impersonation() {
        let google = MockServer::start().await;
        token_exchange().expect(1).mount(&google).await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(403).set_body_json(json!({
                "error": {"code": 403, "status": "PERMISSION_DENIED"},
            })))
            .mount(&google)
            .await;

        let error = datasource(&google).access_token().await.unwrap_err();
        assert!(
            error.to_string().contains("service account impersonation"),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn reports_a_missing_aws_environment() {
        let google = MockServer::start().await;
        let datasource = GoogleWorkloadIdentityDatasourceImpl {
            aws_credentials: None,
            ..datasource(&google)
        };

        let error = datasource.access_token().await.unwrap_err();
        assert!(
            error.to_string().contains("AWS identity"),
            "unexpected error: {error}"
        );
        assert!(google.received_requests().await.unwrap().is_empty());
    }

    /// Replays a freshly signed request against AWS STS, which is what
    /// Google's token exchange does with it. Needs AWS credentials and a
    /// region in the environment.
    #[tokio::test]
    #[ignore = "calls AWS STS with the environment's credentials"]
    async fn aws_sts_accepts_the_signed_request() {
        let signed_request = GoogleWorkloadIdentityDatasourceImpl::new(AUDIENCE, SERVICE_ACCOUNT)
            .await
            .signed_caller_identity_request()
            .await
            .unwrap();

        let mut request = reqwest::Client::new()
            .post(&signed_request.url)
            .header(CONTENT_LENGTH, "0");
        for header in &signed_request.headers {
            if header.key != "host" {
                request = request.header(&header.key, &header.value);
            }
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert!(status.is_success(), "{status}: {body}");
        assert!(body.contains("<GetCallerIdentityResult>"), "{body}");
    }
}
