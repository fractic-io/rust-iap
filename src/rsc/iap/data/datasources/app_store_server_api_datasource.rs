use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use fractic_server_error::ServerError;
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{header::AUTHORIZATION, Method, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::internal::{
    rsc::iap::data::{
        helpers::{ExpiringToken, TokenCache},
        models::{
            app_store_server_api::{
                jws_renewal_info_decoded_payload_model::JwsRenewalInfoDecodedPayloadModel,
                jws_transaction_decoded_payload_model::JwsTransactionDecodedPayloadModel,
                send_test_notification_response::SendTestNotificationResponse,
                status_response_model::StatusResponseModel,
                transaction_info_response_model::TransactionInfoResponseModel,
            },
            app_store_server_notifications::response_body_v2_decoded_payload_model::SubscriptionStatus,
        },
        processors::apple_jws::validate_and_parse_apple_jws,
    },
    rsc::iap::domain::repositories::iap_repository::{
        AppStoreServerApiError, AppStoreServerApiKeyInvalid, PurchaseNotFound,
    },
};

// Public interface.
// ----------------------------------------------------------------------------

#[async_trait]
pub(crate) trait AppStoreServerApiDatasource: Send + Sync {
    /// Get Transaction Info:
    /// https://developer.apple.com/documentation/appstoreserverapi/get_transaction_info
    ///
    /// transactionId:
    ///   The identifier of a transaction that belongs to the customer, and
    ///   which may be an original transaction identifier.
    ///
    /// Fails with `PurchaseNotFound` when the App Store has no such
    /// transaction.
    async fn get_transaction_info(
        &self,
        transaction_id: &str,
    ) -> Result<JwsTransactionDecodedPayloadModel, ServerError>;

    /// Get All Subscription Statuses:
    /// https://developer.apple.com/documentation/appstoreserverapi/get_all_subscription_statuses
    ///
    /// Returns the current status of the subscription that began with the
    /// given transaction, its most recent transaction and, from its renewal
    /// information, the end of its billing grace period.
    ///
    /// originalTransactionId:
    ///   The original transaction identifier of the subscription.
    ///
    /// Fails with `PurchaseNotFound` when the App Store has no such
    /// subscription.
    async fn get_subscription_status(
        &self,
        original_transaction_id: &str,
    ) -> Result<AppStoreSubscription, ServerError>;

    /// Request a test notification from Apple.
    /// https://developer.apple.com/documentation/appstoreserverapi/request_a_test_notification
    async fn request_test_notification(&self, sandbox: bool) -> Result<String, ServerError>;
}

/// A subscription's status, its most recent transaction and, while it is in
/// a billing grace period, when that period ends.
pub(crate) type AppStoreSubscription = (
    SubscriptionStatus,
    JwsTransactionDecodedPayloadModel,
    Option<DateTime<Utc>>,
);

pub(crate) struct AppStoreServerApiDatasourceImpl {
    api_key: EncodingKey,
    key_id: String,
    issuer_id: String,
    bundle_id: String,
    token_cache: TokenCache,
}

#[async_trait]
impl AppStoreServerApiDatasource for AppStoreServerApiDatasourceImpl {
    async fn get_transaction_info(
        &self,
        transaction_id: &str,
    ) -> Result<JwsTransactionDecodedPayloadModel, ServerError> {
        let production_url = format!(
            "https://api.storekit.itunes.apple.com/inApps/v1/transactions/{transaction_id}"
        );
        let sandbox_url = format!(
            "https://api.storekit-sandbox.itunes.apple.com/inApps/v1/transactions/{transaction_id}"
        );
        let response_wrapper: TransactionInfoResponseModel = self
            .callout_with_sandbox_fallback(
                &production_url,
                &sandbox_url,
                "GetTransactionInfo",
                Method::GET,
            )
            .await?;
        signed_answer(
            "GetTransactionInfo",
            &response_wrapper.signed_transaction_info,
        )
        .await
    }

    async fn get_subscription_status(
        &self,
        original_transaction_id: &str,
    ) -> Result<AppStoreSubscription, ServerError> {
        let production_url = format!(
            "https://api.storekit.itunes.apple.com/inApps/v1/subscriptions/{original_transaction_id}"
        );
        let sandbox_url = format!(
            "https://api.storekit-sandbox.itunes.apple.com/inApps/v1/subscriptions/{original_transaction_id}"
        );
        let response: StatusResponseModel = self
            .callout_with_sandbox_fallback(
                &production_url,
                &sandbox_url,
                "GetAllSubscriptionStatuses",
                Method::GET,
            )
            .await?;
        let subscription = response
            .data
            .into_iter()
            .flat_map(|group| group.last_transactions)
            .find(|item| item.original_transaction_id == original_transaction_id)
            .ok_or_else(|| PurchaseNotFound::new())?;
        // The renewal information is read only where it is needed, so that
        // a value in it that this crate does not know cannot fail the status
        // of a subscription outside a grace period.
        let grace_period_expires = match (subscription.status, &subscription.signed_renewal_info) {
            (SubscriptionStatus::BillingGracePeriod, Some(renewal_info)) => {
                signed_answer::<JwsRenewalInfoDecodedPayloadModel>(
                    "GetAllSubscriptionStatuses",
                    renewal_info,
                )
                .await?
                .grace_period_expires_date
            }
            _ => None,
        };
        Ok((
            subscription.status,
            signed_answer(
                "GetAllSubscriptionStatuses",
                &subscription.signed_transaction_info,
            )
            .await?,
            grace_period_expires,
        ))
    }

    async fn request_test_notification(&self, sandbox: bool) -> Result<String, ServerError> {
        let url = match sandbox {
            false => "https://api.storekit.itunes.apple.com/inApps/v1/notifications/test",
            true => "https://api.storekit-sandbox.itunes.apple.com/inApps/v1/notifications/test",
        };
        Ok(self
            .callout::<SendTestNotificationResponse>(url, "RequestTestNotification", Method::POST)
            .await?
            .ok_or_else(|| {
                AppStoreServerApiError::new(
                    "RequestTestNotification",
                    "the App Store answered that it has no such purchase",
                )
            })?
            .test_notification_token)
    }
}

impl AppStoreServerApiDatasourceImpl {
    /// Signs the first token, and so fails with `AppStoreServerApiKeyInvalid`
    /// when `api_key` is not an EC private key in PEM.
    pub(crate) fn new(
        api_key: &str,
        key_id: &str,
        issuer_id: &str,
        bundle_id: &str,
    ) -> Result<Self, ServerError> {
        let mut datasource = Self {
            api_key: EncodingKey::from_ec_pem(api_key.as_bytes())
                .map_err(|e| AppStoreServerApiKeyInvalid::with_debug("invalid key format", &e))?,
            key_id: key_id.to_owned(),
            issuer_id: issuer_id.to_owned(),
            bundle_id: bundle_id.to_owned(),
            token_cache: TokenCache::default(),
        };
        datasource.token_cache = TokenCache::holding(datasource.sign_api_token()?);
        Ok(datasource)
    }
}

// Internal: API token.
// ----------------------------------------------------------------------------

/// Apple refuses a token that expires more than an hour after it was issued.
const TOKEN_LIFETIME: TimeDelta = TimeDelta::minutes(10);

impl AppStoreServerApiDatasourceImpl {
    async fn api_token(&self) -> Result<String, ServerError> {
        self.token_cache
            .get_or_renew(|| async { self.sign_api_token() })
            .await
    }

    /// https://developer.apple.com/documentation/appstoreserverapi/generating-json-web-tokens-for-api-requests
    fn sign_api_token(&self) -> Result<ExpiringToken, ServerError> {
        #[derive(Serialize)]
        struct Claims<'a> {
            iss: &'a str,
            iat: i64,
            exp: i64,
            aud: &'a str,
            bid: &'a str,
        }
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.key_id.clone());
        let issued = Utc::now();
        let expire_time = issued + TOKEN_LIFETIME;
        let claims = Claims {
            iss: &self.issuer_id,
            iat: issued.timestamp(),
            exp: expire_time.timestamp(),
            aud: "appstoreconnect-v1",
            bid: &self.bundle_id,
        };
        Ok(ExpiringToken {
            token: jsonwebtoken::encode(&header, &claims, &self.api_key).map_err(|e| {
                AppStoreServerApiKeyInvalid::with_debug("failed to sign the API token", &e)
            })?,
            expire_time,
        })
    }
}

// Internal: Callouts.
// ----------------------------------------------------------------------------

impl AppStoreServerApiDatasourceImpl {
    async fn callout_with_sandbox_fallback<T: DeserializeOwned>(
        &self,
        production_url: &str,
        sandbox_url: &str,
        function_name: &str,
        method: Method,
    ) -> Result<T, ServerError> {
        // As per Apple's documentation, try production endpoint first. If it
        // does not know the purchase or fails, try checking the sandbox.
        //
        // If both fail, we will return the error from the production callout.
        match self
            .callout(production_url, function_name, method.clone())
            .await
        {
            Ok(Some(production_response)) => Ok(production_response),
            Ok(None) => self
                .callout(sandbox_url, function_name, method)
                .await?
                .ok_or_else(|| PurchaseNotFound::new()),
            Err(production_error) => match self.callout(sandbox_url, function_name, method).await {
                Ok(Some(sandbox_response)) => Ok(sandbox_response),
                _ => Err(production_error),
            },
        }
    }

    /// `None` when the App Store answers that it has no such purchase (see
    /// `says_no_such_purchase`), which for a purchase made in the other
    /// environment is the expected answer and so no error.
    async fn callout<T: DeserializeOwned>(
        &self,
        url: &str,
        function_name: &str,
        method: Method,
    ) -> Result<Option<T>, ServerError> {
        let client = reqwest::Client::new();
        let builder = client.request(method, url);
        let response = builder
            .header(AUTHORIZATION, format!("Bearer {}", self.api_token().await?))
            .send()
            .await
            .map_err(|e| {
                AppStoreServerApiError::with_debug(function_name, "callout failed to send", &e)
            })?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            if says_no_such_purchase(status, &body) {
                return Ok(None);
            }
            return Err(AppStoreServerApiError::with_debug(
                function_name,
                &format!("callout returned with {status} status code"),
                &body,
            ));
        }

        response.json().await.map(Some).map_err(|e| {
            AppStoreServerApiError::with_debug(
                function_name,
                "failed to parse callout response",
                &e,
            )
        })
    }
}

// Helpers.
// ----------------------------------------------------------------------------

/// What the App Store signed in its answer to `function_name`. An answer that
/// cannot be verified or read says nothing about the purchase, so it is an
/// error of the call: the sensitive error it would otherwise end in tells a
/// caller that the store refuses the purchase.
async fn signed_answer<T: DeserializeOwned>(
    function_name: &str,
    jws: &str,
) -> Result<T, ServerError> {
    validate_and_parse_apple_jws(jws).await.map_err(|e| {
        AppStoreServerApiError::with_debug(
            function_name,
            "the signed answer could not be verified or read",
            &e,
        )
    })
}

/// Whether an error answer says that the App Store has no such transaction,
/// as opposed to a request it could not serve. Only the first lets a caller
/// refuse the purchase. Apple answers both with 404 and tells them apart by
/// `errorCode`: `TransactionIdNotFoundError` (4040010) and
/// `OriginalTransactionIdNotFoundError` (4040005) are about the purchase,
/// while an unknown app or account, or a retryable failure, is not.
fn says_no_such_purchase(status: StatusCode, body: &str) -> bool {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct ErrorBody {
        error_code: i64,
    }
    status == StatusCode::NOT_FOUND
        && serde_json::from_str::<ErrorBody>(body)
            .is_ok_and(|body| matches!(body.error_code, 4040005 | 4040010))
}

// Tests.
// ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use fractic_server_error::ServerErrorBehaviour;
    use jsonwebtoken::{DecodingKey, Validation};
    use openssl::{
        ec::{EcGroup, EcKey},
        nid::Nid,
        pkey::{PKey, Private},
    };
    use serde_json::Value;

    use super::*;
    use crate::internal::rsc::iap::data::helpers::MIN_REMAINING_LIFETIME;

    fn api_key() -> PKey<Private> {
        let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
        PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn test_unreadable_signed_answer_is_an_error_of_the_call() {
        let unreadable =
            signed_answer::<JwsTransactionDecodedPayloadModel>("GetTransactionInfo", "not a JWS")
                .await
                .unwrap_err();
        assert_eq!(
            unreadable.behaviour(),
            ServerErrorBehaviour::ReturnInternalServerError
        );
    }

    #[test]
    fn test_only_answers_about_the_purchase_say_that_it_does_not_exist() {
        let says = |code: i64| {
            says_no_such_purchase(
                StatusCode::NOT_FOUND,
                &format!(r#"{{"errorCode": {code}, "errorMessage": "m"}}"#),
            )
        };
        assert!(says(4040010));
        assert!(says(4040005));

        // An unknown account or app, a retryable failure, a 404 without
        // Apple's error body, and another status.
        for code in [4040001, 4040002, 4040003, 4040004, 4040006] {
            assert!(!says(code), "{code}");
        }
        assert!(!says_no_such_purchase(StatusCode::NOT_FOUND, "not JSON"));
        assert!(!says_no_such_purchase(
            StatusCode::BAD_REQUEST,
            r#"{"errorCode": 4040010}"#
        ));
    }

    fn datasource(api_key: &PKey<Private>) -> AppStoreServerApiDatasourceImpl {
        let pem = String::from_utf8(api_key.private_key_to_pem_pkcs8().unwrap()).unwrap();
        AppStoreServerApiDatasourceImpl::new(&pem, "KEY123", "issuer", "com.example.app").unwrap()
    }

    /// The claims of `token`, after checking its signature by `api_key`.
    fn claims(token: &str, api_key: &PKey<Private>) -> Value {
        let decoding_key = DecodingKey::from_ec_pem(&api_key.public_key_to_pem().unwrap()).unwrap();
        let mut validation = Validation::new(Algorithm::ES256);
        validation.set_audience(&["appstoreconnect-v1"]);
        jsonwebtoken::decode::<Value>(token, &decoding_key, &validation)
            .unwrap()
            .claims
    }

    #[test]
    fn refuses_a_key_that_is_not_an_ec_private_key() {
        assert!(
            AppStoreServerApiDatasourceImpl::new("not a key", "KEY123", "issuer", "app").is_err()
        );
    }

    #[tokio::test]
    async fn signs_a_token_for_the_app() {
        let api_key = api_key();
        let token = datasource(&api_key).api_token().await.unwrap();

        let claims = claims(&token, &api_key);
        assert_eq!(claims["iss"], "issuer");
        assert_eq!(claims["bid"], "com.example.app");
        let header = jsonwebtoken::decode_header(&token).unwrap();
        assert_eq!(header.kid.as_deref(), Some("KEY123"));
    }

    #[tokio::test]
    async fn reuses_a_token_until_shortly_before_it_expires() {
        let datasource = AppStoreServerApiDatasourceImpl {
            token_cache: TokenCache::holding(ExpiringToken {
                token: "cached".to_owned(),
                expire_time: Utc::now() + MIN_REMAINING_LIFETIME + TimeDelta::seconds(30),
            }),
            ..datasource(&api_key())
        };
        assert_eq!(datasource.api_token().await.unwrap(), "cached");
    }

    #[tokio::test]
    async fn renews_a_token_that_is_about_to_expire() {
        let api_key = api_key();
        let datasource = AppStoreServerApiDatasourceImpl {
            token_cache: TokenCache::holding(ExpiringToken {
                token: "about to expire".to_owned(),
                expire_time: Utc::now() + MIN_REMAINING_LIFETIME - TimeDelta::seconds(30),
            }),
            ..datasource(&api_key)
        };

        let token = datasource.api_token().await.unwrap();
        assert_ne!(token, "about to expire");
        let expires_in = claims(&token, &api_key)["exp"].as_i64().unwrap() - Utc::now().timestamp();
        assert!(expires_in > MIN_REMAINING_LIFETIME.num_seconds());
    }
}
