use std::time::Duration;

use async_trait::async_trait;
use base64::{prelude::BASE64_STANDARD, Engine as _};
use fractic_server_error::ServerError;
use jwtk::{jwk::RemoteJwksVerifier, OneOrMany};
use once_cell::sync::Lazy;

use crate::internal::{
    cfg::GOOGLE_JWK_URL,
    rsc::iap::data::models::google_cloud_rtdn_notifications::{
        developer_notification_model::DeveloperNotificationModel, pub_sub_model::PubSubModel,
    },
    rsc::iap::domain::repositories::iap_repository::{
        GoogleCloudRtdnNotificationParseError, InvalidGoogleSignature,
    },
};

#[async_trait]
pub(crate) trait GoogleCloudRtdnNotificationDatasource: Send + Sync {
    /// Parse Google Cloud RTDN Notification:
    /// https://developer.android.com/google/play/billing/rtdn-reference
    ///
    /// body:
    ///   The raw POST body of the notification.
    async fn parse_notification(
        &self,
        authorization_header: &str,
        body: &str,
    ) -> Result<(PubSubModel, DeveloperNotificationModel), ServerError>;
}

pub(crate) struct GoogleCloudRtdnNotificationDatasourceImpl {
    expected_aud: String,
}

#[async_trait]
impl GoogleCloudRtdnNotificationDatasource for GoogleCloudRtdnNotificationDatasourceImpl {
    async fn parse_notification(
        &self,
        authorization_header: &str,
        body: &str,
    ) -> Result<(PubSubModel, DeveloperNotificationModel), ServerError> {
        validate_google_header(authorization_header, &self.expected_aud).await?;
        let wrapper: PubSubModel = serde_json::from_str(body).map_err(|e| {
            GoogleCloudRtdnNotificationParseError::with_debug("failed to parse Pub/Sub wrapper", &e)
        })?;
        let decoded_message = BASE64_STANDARD
            .decode(wrapper.message.data.clone())
            .map_err(|e| {
                GoogleCloudRtdnNotificationParseError::with_debug(
                    "failed to base64-decode notification struct",
                    &e,
                )
            })?;
        Ok((
            wrapper,
            serde_json::from_slice(&decoded_message).map_err(|e| {
                GoogleCloudRtdnNotificationParseError::with_debug(
                    "failed to parse notification struct",
                    &e,
                )
            })?,
        ))
    }
}

impl GoogleCloudRtdnNotificationDatasourceImpl {
    pub(crate) fn new(expected_aud: String) -> Self {
        Self { expected_aud }
    }
}

// Helpers.
// ----------------------------------------------------------------------------

static GOOGLE_JWK_VERIFIER: Lazy<RemoteJwksVerifier> = Lazy::new(|| {
    RemoteJwksVerifier::new(GOOGLE_JWK_URL.to_owned(), None, Duration::from_secs(300))
});

/// Validates that the jwt is signed by Google.
async fn validate_google_header(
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
