//! The crate's public interface. Every name a client imports is listed here
//! and reached at the crate root.

mod util;

// The util and what it is built from.
pub use crate::internal::cfg::config::{AppStoreConfig, GooglePlayConfig, IapConfig};
pub use util::IapUtil;

// The context views, with the items `define_ctx_view!` generates next to them.
pub use crate::internal::cfg::context::*;

// Entities.
pub use crate::internal::rsc::iap::entities::{
    ConsumableDetails, IapConsumableId, IapDetails, IapGenericDetails, IapNonConsumableId,
    IapPurchaseId, IapSubscriptionId, IapTypeSpecificDetails, IapUpdateNotification, MaybeKnown,
    NonConsumableDetails, NotificationDetails, PriceInfo, SubscriptionDetails,
    SubscriptionEndReason,
};

// Errors.
pub use crate::internal::rsc::iap::repositories::iap_repository::{
    AppStoreServerApiError, AppStoreServerApiInvalidResponse, AppStoreServerApiKeyInvalid,
    AppStoreServerNotificationParseError, GoogleCloudRtdnNotificationParseError,
    GooglePlayDeveloperApiError, GooglePlayDeveloperApiInvalidResponse,
    GoogleWorkloadIdentityError, InvalidAppleSignature, InvalidGoogleSignature, InvalidJws,
    NoDetailsForProductType, NotActive, NotificationNotConfirmedByStore, PurchaseNotFound,
    PurchaseOfAnotherProduct, StoreNotConfigured,
};
