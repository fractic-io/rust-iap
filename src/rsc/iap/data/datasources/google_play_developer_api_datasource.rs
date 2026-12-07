use std::any::TypeId;

use async_trait::async_trait;
use fractic_server_error::ServerError;
use reqwest::{
    header::{AUTHORIZATION, CONTENT_LENGTH},
    Method, StatusCode,
};
use serde::{de::DeserializeOwned, Deserialize};

use crate::internal::{
    rsc::iap::data::datasources::google_workload_identity_datasource::{
        GoogleWorkloadIdentityDatasource, GoogleWorkloadIdentityDatasourceImpl,
    },
    rsc::iap::data::models::google_play_developer_api::{
        in_app_product_model::InAppProductModel, product_purchase_model::ProductPurchaseModel,
        product_purchase_v2_model::ProductPurchaseV2Model,
        subscription_purchase_v2_model::SubscriptionPurchaseV2Model,
    },
    rsc::iap::domain::repositories::iap_repository::{
        GooglePlayDeveloperApiError, PurchaseNotFound,
    },
};

#[async_trait]
pub(crate) trait GooglePlayDeveloperApiDatasource: Send + Sync {
    /// purchases.products.get:
    /// https://developers.google.com/android-publisher/api-ref/rest/v3/purchases.products/get
    ///
    /// packageName:
    ///   The package name of the application the inapp product was sold in (for
    ///   example, 'com.some.thing').
    /// productId:
    ///   The inapp product SKU (for example, 'com.some.thing.inapp1').
    /// token:
    ///   The token provided to the user's device when the inapp product was
    ///   purchased.
    ///
    /// This and the other two purchase reads fail with `PurchaseNotFound`
    /// when Google Play has no such purchase, or no longer has it.
    async fn get_product_purchase(
        &self,
        package_name: &str,
        product_id: &str,
        token: &str,
    ) -> Result<ProductPurchaseModel, ServerError>;

    /// purchases.productsv2.getproductpurchasev2:
    /// https://developers.google.com/android-publisher/api-ref/rest/v3/purchases.productsv2/getproductpurchasev2
    ///
    /// packageName:
    ///   The package name of the application the inapp product was sold in (for
    ///   example, 'com.some.thing').
    /// token:
    ///   The token provided to the user's device when the inapp product was
    ///   purchased.
    async fn get_product_purchase_v2(
        &self,
        package_name: &str,
        token: &str,
    ) -> Result<ProductPurchaseV2Model, ServerError>;

    /// purchases.subscriptionsv2.get:
    /// https://developers.google.com/android-publisher/api-ref/rest/v3/purchases.subscriptionsv2/get
    ///
    /// packageName:
    ///   The package of the application for which this subscription was
    ///   purchased (for example, 'com.some.thing').
    /// token:
    ///   The token provided to the user's device when the subscription was
    ///   purchased.
    async fn get_subscription_purchase_v2(
        &self,
        package_name: &str,
        token: &str,
    ) -> Result<SubscriptionPurchaseV2Model, ServerError>;

    /// inappproducts.get:
    /// https://developers.google.com/android-publisher/api-ref/rest/v3/inappproducts/get
    ///
    /// packageName:
    ///   Package name of the app.
    /// sku:
    ///   Unique identifier for the in-app product.
    async fn get_in_app_product(
        &self,
        package_name: &str,
        sku: &str,
    ) -> Result<InAppProductModel, ServerError>;

    /// purchases.products.consume:
    /// https://developers.google.com/android-publisher/api-ref/rest/v3/purchases.products/consume
    ///
    /// packageName:
    ///   The package name of the application the inapp product was sold in (for
    ///   example, 'com.some.thing').
    /// productId:
    ///   The inapp product SKU (for example, 'com.some.thing.inapp1').
    /// token:
    ///   The token provided to the user's device when the inapp product was
    ///   purchased.
    async fn consume_product_purchase(
        &self,
        package_name: &str,
        product_id: &str,
        token: &str,
    ) -> Result<(), ServerError>;
}

pub(crate) struct GooglePlayDeveloperApiDatasourceImpl<
    DS = GoogleWorkloadIdentityDatasourceImpl, // Default.
> where
    DS: GoogleWorkloadIdentityDatasource,
{
    google_workload_identity_datasource: DS,
}

#[async_trait]
impl<DS> GooglePlayDeveloperApiDatasource for GooglePlayDeveloperApiDatasourceImpl<DS>
where
    DS: GoogleWorkloadIdentityDatasource,
{
    async fn get_product_purchase(
        &self,
        package_name: &str,
        product_id: &str,
        token: &str,
    ) -> Result<ProductPurchaseModel, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/products/{product_id}/tokens/{token}");
        self.purchase_callout(&url, "purchases.products.get").await
    }

    async fn get_product_purchase_v2(
        &self,
        package_name: &str,
        token: &str,
    ) -> Result<ProductPurchaseV2Model, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/productsv2/tokens/{token}");
        self.purchase_callout(&url, "purchases.productsv2.getproductpurchasev2")
            .await
    }

    async fn get_subscription_purchase_v2(
        &self,
        package_name: &str,
        token: &str,
    ) -> Result<SubscriptionPurchaseV2Model, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/subscriptionsv2/tokens/{token}");
        self.purchase_callout(&url, "purchases.subscriptionsv2.get")
            .await
    }

    async fn get_in_app_product(
        &self,
        package_name: &str,
        sku: &str,
    ) -> Result<InAppProductModel, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/inappproducts/{sku}");
        self.callout(&url, "inappproducts.get", Method::GET)
            .await?
            .ok_or_else(|| missing("inappproducts.get"))
    }

    async fn consume_product_purchase(
        &self,
        package_name: &str,
        product_id: &str,
        token: &str,
    ) -> Result<(), ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/products/{product_id}/tokens/{token}:consume");
        self.callout(&url, "purchases.products.consume", Method::POST)
            .await?
            .ok_or_else(|| missing("purchases.products.consume"))
    }
}

impl GooglePlayDeveloperApiDatasourceImpl {
    pub(crate) async fn new(
        google_workload_identity_audience: &str,
        google_service_account: &str,
    ) -> Self {
        Self {
            google_workload_identity_datasource: GoogleWorkloadIdentityDatasourceImpl::new(
                google_workload_identity_audience,
                google_service_account,
            )
            .await,
        }
    }
}

impl<DS> GooglePlayDeveloperApiDatasourceImpl<DS>
where
    DS: GoogleWorkloadIdentityDatasource,
{
    /// Reads a purchase.
    async fn purchase_callout<T: DeserializeOwned + 'static>(
        &self,
        url: &str,
        function_name: &str,
    ) -> Result<T, ServerError> {
        self.callout(url, function_name, Method::GET)
            .await?
            .ok_or_else(|| PurchaseNotFound::new())
    }

    /// `None` when Google Play answers that it has no such purchase (see
    /// `says_no_such_purchase`).
    async fn callout<T: DeserializeOwned + 'static>(
        &self,
        url: &str,
        function_name: &str,
        method: Method,
    ) -> Result<Option<T>, ServerError> {
        let client = reqwest::Client::new();
        let builder = client.request(method, url);
        let access_token = self
            .google_workload_identity_datasource
            .access_token()
            .await?;
        let response = builder
            .header(AUTHORIZATION, format!("Bearer {access_token}"))
            .header(CONTENT_LENGTH, "0")
            .send()
            .await
            .map_err(|e| {
                GooglePlayDeveloperApiError::with_debug(function_name, "callout failed to send", &e)
            })?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            if says_no_such_purchase(status, &body) {
                return Ok(None);
            }
            return Err(GooglePlayDeveloperApiError::with_debug(
                function_name,
                &format!("callout returned with {status} status code"),
                &body,
            ));
        }

        // NOTE:
        //   Response from callout does not contain Authorization header (for
        //   Google, only server-to-server notifications do).

        if TypeId::of::<T>() == TypeId::of::<()>() {
            return Ok(Some(unsafe { std::mem::zeroed() })); // Safe because () has no data.
        }

        response.json().await.map(Some).map_err(|e| {
            GooglePlayDeveloperApiError::with_debug(
                function_name,
                "failed to parse callout response",
                &e,
            )
        })
    }
}

// Helpers.
// ----------------------------------------------------------------------------

fn missing(function_name: &str) -> ServerError {
    GooglePlayDeveloperApiError::new(
        function_name,
        "Google Play has no purchase under the callout's URL",
    )
}

/// Whether an error answer says that Google Play has no purchase under the
/// requested URL, as opposed to a request it could not serve. Only the first
/// lets a caller refuse the purchase, so an answer counts only when it is
/// about the purchase:
///
/// - 410: the purchase is too old to be kept.
/// - 404, unless it is the application that was not found, which is a wrong
///   package name in the configuration.
/// - 400 with the reason `invalid` (a token Google Play never issued) or
///   `purchaseTokenDoesNotMatchProductId` (a token of another product).
fn says_no_such_purchase(status: StatusCode, body: &str) -> bool {
    #[derive(Deserialize)]
    struct ErrorBody {
        error: ErrorDetails,
    }
    #[derive(Deserialize)]
    struct ErrorDetails {
        #[serde(default)]
        errors: Vec<ErrorItem>,
    }
    #[derive(Deserialize)]
    struct ErrorItem {
        reason: Option<String>,
    }
    let reason = serde_json::from_str::<ErrorBody>(body)
        .ok()
        .and_then(|body| body.error.errors.into_iter().next())
        .and_then(|item| item.reason);
    match status {
        StatusCode::GONE => true,
        StatusCode::NOT_FOUND => reason.as_deref() != Some("applicationNotFound"),
        StatusCode::BAD_REQUEST => matches!(
            reason.as_deref(),
            Some("invalid" | "purchaseTokenDoesNotMatchProductId")
        ),
        _ => false,
    }
}

// Tests.
// ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn error_body(code: u16, reason: &str) -> String {
        format!(
            r#"{{"error": {{"code": {code}, "message": "m", "errors": [{{"message": "m", "domain": "global", "reason": "{reason}"}}]}}}}"#
        )
    }

    #[test]
    fn test_only_answers_about_the_purchase_say_that_it_does_not_exist() {
        let says = |status: StatusCode, reason: &str| {
            says_no_such_purchase(status, &error_body(status.as_u16(), reason))
        };
        // A token Google Play never issued, a token of another product, and
        // a one-time purchase's token read as a subscription.
        assert!(says(StatusCode::BAD_REQUEST, "invalid"));
        assert!(says(
            StatusCode::BAD_REQUEST,
            "purchaseTokenDoesNotMatchProductId"
        ));
        assert!(says(StatusCode::NOT_FOUND, "notFound"));
        assert!(says_no_such_purchase(StatusCode::GONE, ""));
        assert!(says_no_such_purchase(StatusCode::NOT_FOUND, "not JSON"));

        // A wrong package name, a request Google Play calls malformed for
        // another reason, and what is not about the request at all.
        assert!(!says(StatusCode::NOT_FOUND, "applicationNotFound"));
        assert!(!says(StatusCode::BAD_REQUEST, "required"));
        assert!(!says_no_such_purchase(StatusCode::BAD_REQUEST, "not JSON"));
        assert!(!says(StatusCode::FORBIDDEN, "permissionDenied"));
        assert!(!says(StatusCode::INTERNAL_SERVER_ERROR, "backendError"));
    }
}
