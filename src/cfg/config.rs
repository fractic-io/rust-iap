use crate::internal::cfg::context::{AppStoreCtxView, GooglePlayCtxView};

// Definitions.
// ----------------------------------------------------------------------------

/// The stores an app sells on. A call that needs a store left out fails with
/// `StoreNotConfigured`.
#[derive(Clone, Default)]
pub struct IapConfig {
    pub app_store: Option<AppStoreConfig>,
    pub google_play: Option<GooglePlayConfig>,
}

#[derive(Clone)]
pub struct AppStoreConfig {
    /// The app's bundle id.
    pub bundle_id: String,
    /// The App Store Server API key (the PEM contents of the `.p8` file),
    /// its key id and the issuer id, from App Store Connect.
    pub api_key: String,
    pub key_id: String,
    pub issuer_id: String,
}

#[derive(Clone)]
pub struct GooglePlayConfig {
    /// The app's package name.
    pub package_name: String,
    /// The full resource name of the workload identity pool provider that
    /// trusts the AWS account the process runs in
    /// (`//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>`).
    pub workload_identity_audience: String,
    /// The email of the service account that calls the Google Play Developer
    /// API.
    pub service_account: String,
    /// The audience of the Pub/Sub push subscription that delivers real-time
    /// developer notifications.
    pub rtdn_audience: String,
}

// Public interface.
// ----------------------------------------------------------------------------

impl AppStoreConfig {
    /// The App Store settings, with the API key and its ids from `ctx`.
    pub fn from_ctx(ctx: &dyn AppStoreCtxView, bundle_id: impl Into<String>) -> Self {
        Self {
            bundle_id: bundle_id.into(),
            api_key: ctx.apple_api_key().clone(),
            key_id: ctx.apple_key_id().clone(),
            issuer_id: ctx.apple_issuer_id().clone(),
        }
    }
}

impl GooglePlayConfig {
    /// The Google Play settings, with the workload identity audience and the
    /// service account from `ctx`.
    pub fn from_ctx(
        ctx: &dyn GooglePlayCtxView,
        package_name: impl Into<String>,
        rtdn_audience: impl Into<String>,
    ) -> Self {
        Self {
            package_name: package_name.into(),
            workload_identity_audience: ctx.google_workload_identity_audience().clone(),
            service_account: ctx.google_service_account().clone(),
            rtdn_audience: rtdn_audience.into(),
        }
    }
}
