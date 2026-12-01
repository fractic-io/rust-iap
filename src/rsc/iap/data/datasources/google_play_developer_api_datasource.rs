use std::any::TypeId;

use async_trait::async_trait;
use fractic_server_error::ServerError;
use reqwest::header::{AUTHORIZATION, CONTENT_LENGTH};
use serde::de::DeserializeOwned;

use crate::internal::{
    rsc::iap::data::datasources::google_workload_identity_datasource::{
        GoogleWorkloadIdentityDatasource, GoogleWorkloadIdentityDatasourceImpl,
    },
    rsc::iap::data::models::google_play_developer_api::{
        in_app_product_model::InAppProductModel, product_purchase_model::ProductPurchaseModel,
        product_purchase_v2_model::ProductPurchaseV2Model,
        subscription_purchase_v2_model::SubscriptionPurchaseV2Model,
    },
    rsc::iap::domain::repositories::iap_repository::GooglePlayDeveloperApiError,
};

#[derive(Debug, Clone, Copy)]
enum Method {
    Post,
    Get,
}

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
        self.callout(&url, "purchases.products.get", Method::Get)
            .await
    }

    async fn get_product_purchase_v2(
        &self,
        package_name: &str,
        token: &str,
    ) -> Result<ProductPurchaseV2Model, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/productsv2/tokens/{token}");
        self.callout(
            &url,
            "purchases.productsv2.getproductpurchasev2",
            Method::Get,
        )
        .await
    }

    async fn get_subscription_purchase_v2(
        &self,
        package_name: &str,
        token: &str,
    ) -> Result<SubscriptionPurchaseV2Model, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/subscriptionsv2/tokens/{token}");
        self.callout(&url, "purchases.subscriptionsv2.get", Method::Get)
            .await
    }

    async fn get_in_app_product(
        &self,
        package_name: &str,
        sku: &str,
    ) -> Result<InAppProductModel, ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/inappproducts/{sku}");
        self.callout(&url, "inappproducts.get", Method::Get).await
    }

    async fn consume_product_purchase(
        &self,
        package_name: &str,
        product_id: &str,
        token: &str,
    ) -> Result<(), ServerError> {
        let url = format!("https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{package_name}/purchases/products/{product_id}/tokens/{token}:consume");
        self.callout(&url, "purchases.products.consume", Method::Post)
            .await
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
    async fn callout<T: DeserializeOwned + 'static>(
        &self,
        url: &str,
        function_name: &str,
        method: Method,
    ) -> Result<T, ServerError> {
        let client = reqwest::Client::new();
        let builder = match method {
            Method::Post => client.post(url),
            Method::Get => client.get(url),
        };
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

        if !response.status().is_success() {
            return Err(GooglePlayDeveloperApiError::with_debug(
                function_name,
                &format!("callout returned with {} status code", response.status()),
                &response.text().await.unwrap_or_default(),
            ));
        }

        // NOTE:
        //   Response from callout does not contain Authorization header (for
        //   Google, only server-to-server notifications do).

        if TypeId::of::<T>() == TypeId::of::<()>() {
            return Ok(unsafe { std::mem::zeroed() }); // Safe because () has no data.
        }

        response.json().await.map_err(|e| {
            GooglePlayDeveloperApiError::with_debug(
                function_name,
                "failed to parse callout response",
                &e,
            )
        })
    }
}
