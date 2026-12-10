use async_trait::async_trait;
use fractic_server_error::{
    define_critical_error, define_internal_error, define_sensitive_error, ServerError,
};

use crate::internal::{
    rsc::iap::data::repositories_impl::iap_repository_impl::IapRepositoryImpl,
    rsc::iap::domain::entities::{
        iap_details::{
            ConsumableDetails, IapDetails, IapTypeSpecificDetails, NonConsumableDetails,
            SubscriptionDetails,
        },
        iap_product_id::{
            private::IapProductId, IapConsumableId, IapNonConsumableId, IapSubscriptionId,
        },
        iap_purchase_id::IapPurchaseId,
        iap_update_notification::IapUpdateNotification,
    },
};

// General.
define_sensitive_error!(
    NotActive,
    "In-app-purchase exists, but is not currently valid / active."
);
define_sensitive_error!(PurchaseNotFound, "The store has no such purchase.");
define_sensitive_error!(
    PurchaseOfAnotherProduct,
    "The purchase is not of the requested product: {details}.",
    { details: &str }
);
define_critical_error!(
    NoDetailsForProductType,
    "A {purchase} has no {product_type} details.",
    { purchase: &str, product_type: &str }
);
define_internal_error!(
    StoreNotConfigured,
    "'{operation}' needs {store}, which is not configured.",
    { store: &str, operation: &str }
);

// Google workload identity federation.
define_internal_error!(
    GoogleWorkloadIdentityError,
    "Error getting a Google access token by workload identity federation ({step}): {details}.",
    { step: &str, details: &str }
);

// Google Play Developer API.
define_internal_error!(
    GooglePlayDeveloperApiError,
    "Error calling Google Play Developer API '{function_name}': {details}.",
    { function_name: &str, details: &str }
);
define_internal_error!(
    GooglePlayDeveloperApiInvalidResponse,
    "Invalid response from Google Play Developer API: {details}.",
    { details: &str }
);

// Google Cloud RTDN Notifications.
define_internal_error!(
    GoogleCloudRtdnNotificationParseError,
    "Error parsing Google Cloud RTDN notification: {details}.",
    { details: &str }
);

// App Store Server API.
define_internal_error!(
    AppStoreServerApiKeyInvalid,
    "Invalid App Store Server API key: {details}.",
    { details: &str }
);
define_internal_error!(
    AppStoreServerApiError,
    "Error calling App Store Server API '{function_name}': {details}.",
    { function_name: &str, details: &str }
);
define_internal_error!(
    AppStoreServerApiInvalidResponse,
    "Invalid response from App Store Server API: {details}.",
    { details: &str }
);

// App Store Server Notifications.
define_internal_error!(
    AppStoreServerNotificationParseError,
    "Error parsing App Store Server notification."
);

// Server notifications.
define_sensitive_error!(
    NotificationNotConfirmedByStore,
    "The store's own record does not show what the notification reports ({details}).",
    { details: &str }
);

// JWS / JWT decoding and signature verification.
define_sensitive_error!(
    InvalidGoogleSignature,
    "Unable to verify the message was signed by Google (invalid component: {invalid_component}).",
    { invalid_component: &str }
);
define_sensitive_error!(
    InvalidAppleSignature,
    "Unable to verify the message was signed by Apple (invalid component: {invalid_component}).",
    { invalid_component: &str }
);
define_sensitive_error!(
    InvalidJws,
    "Unable to decode JWS payload: {details}.",
    { details: &str }
);

/// A product id, which says what details a purchase of the product has.
pub trait TypedProductId: IapProductId {
    type DetailsType: IapTypeSpecificDetails;

    fn details_of(purchase: &impl StorePurchase) -> Result<Self::DetailsType, ServerError>;
}

/// A purchase as one store reports it. Asked for the details of a product type
/// its kind of purchase cannot have, such as the consumable details of a Google
/// Play subscription purchase, it returns `NoDetailsForProductType`.
pub trait StorePurchase {
    fn non_consumable_details(&self) -> Result<NonConsumableDetails, ServerError>;
    fn consumable_details(&self) -> Result<ConsumableDetails, ServerError>;
    fn subscription_details(&self) -> Result<SubscriptionDetails, ServerError>;
}

impl TypedProductId for IapNonConsumableId {
    type DetailsType = NonConsumableDetails;

    fn details_of(purchase: &impl StorePurchase) -> Result<Self::DetailsType, ServerError> {
        purchase.non_consumable_details()
    }
}

impl TypedProductId for IapConsumableId {
    type DetailsType = ConsumableDetails;

    fn details_of(purchase: &impl StorePurchase) -> Result<Self::DetailsType, ServerError> {
        purchase.consumable_details()
    }
}

impl TypedProductId for IapSubscriptionId {
    type DetailsType = SubscriptionDetails;

    fn details_of(purchase: &impl StorePurchase) -> Result<Self::DetailsType, ServerError> {
        purchase.subscription_details()
    }
}

#[async_trait]
pub trait IapRepository: Send + Sync {
    async fn verify_and_get_details<T: TypedProductId>(
        &self,
        product_id: T,
        purchase_id: IapPurchaseId,
        include_price_info: bool,
    ) -> Result<IapDetails<T::DetailsType>, ServerError>;

    async fn consume(
        &self,
        product_id: IapConsumableId,
        purchase_id: IapPurchaseId,
    ) -> Result<(), ServerError>;

    async fn parse_apple_notification(
        &self,
        body: &str,
    ) -> Result<IapUpdateNotification, ServerError>;

    async fn parse_google_notification(
        &self,
        authorization_header: &str,
        body: &str,
    ) -> Result<IapUpdateNotification, ServerError>;

    async fn request_apple_test_notification(&self, sandbox: bool) -> Result<String, ServerError>;
}

// Default implementation.
// ----------------------------------------------------------------------------

/// The default implementation, named as a type so that it can be stored in a
/// field: `IapRepository` has a generic method and cannot be used as `dyn`.
pub(crate) type DefaultIapRepository = IapRepositoryImpl;
