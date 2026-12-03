use fractic_server_error::ServerError;

use crate::internal::{
    cfg::IapCtxView,
    rsc::iap::{
        entities::{
            iap_details::IapDetails, iap_product_id::IapConsumableId,
            iap_purchase_id::IapPurchaseId, iap_update_notification::IapUpdateNotification,
        },
        repositories::iap_repository::{DefaultIapRepository, IapRepository as _, TypedProductId},
    },
};

// Public interface.
// ----------------------------------------------------------------------------

/// Verifies purchases and server notifications from the App Store and Google
/// Play.
pub struct IapUtil {
    iap_repository: DefaultIapRepository,
}

impl IapUtil {
    /// Verify the authenticity of a purchase, and return the purchase details retrieved
    /// from the respective platform's API, abstracted into a platform-generic struct.
    ///
    /// If 'include_price_info' is true, the price and currency information will
    /// also be populated. For Google Play purchases, this requires an
    /// additional callout.
    ///
    /// This callout will fail if the purchase does not exist, or if it is not
    /// in an active state (ex. voided or subscription cancelled).
    pub async fn verify_and_get_details<T: TypedProductId>(
        &self,
        product_id: T,
        purchase_id: IapPurchaseId,
        include_price_info: bool,
    ) -> Result<IapDetails<T::DetailsType>, ServerError> {
        self.iap_repository
            .verify_and_get_details(product_id, purchase_id, include_price_info)
            .await
    }

    /// Mark a consumable product as consumed.
    ///
    /// Currently, this only has an effect on Google Play purchases. Apple
    /// already assumes consumable products are consumed upon purchase, and
    /// there is no API endpoint to consume them manually.
    pub async fn consume(
        &self,
        product_id: IapConsumableId,
        purchase_id: IapPurchaseId,
    ) -> Result<(), ServerError> {
        self.iap_repository.consume(product_id, purchase_id).await
    }

    /// Verify the notification authenticity (signed by Apple), and parse body
    /// into a generic update notification.
    ///
    /// The notification only says which purchase changed. What the returned
    /// notification reports about the purchase is read from the App Store
    /// Server API, and the call fails with `NotificationNotConfirmedByStore`
    /// when the store's record does not show the reported change (a refund of
    /// a transaction that is not revoked, the end of a subscription that is
    /// still active).
    pub async fn parse_apple_notification(
        &self,
        body: &str,
    ) -> Result<IapUpdateNotification, ServerError> {
        self.iap_repository.parse_apple_notification(body).await
    }

    /// Verify the notification authenticity (signed by Google), and parse body
    /// into a generic update notification.
    ///
    /// The notification only says which purchase changed. What the returned
    /// notification reports about the purchase is read from the Google Play
    /// Developer API, and the call fails with `NotificationNotConfirmedByStore`
    /// when the store's record does not show the reported change.
    ///
    /// NOTE: To verify Google's signature, this function calls out to Google's
    /// OAuth endpoint.
    pub async fn parse_google_notification(
        &self,
        authorization_header: &str,
        body: &str,
    ) -> Result<IapUpdateNotification, ServerError> {
        self.iap_repository
            .parse_google_notification(authorization_header, body)
            .await
    }

    /// Request a server-to-server notification of type 'TEST' from Apple.
    ///
    /// Currently, the only way to request test notifications from Apple is
    /// through the API. For Google Play, one can simply request test
    /// notifications in the console.
    ///
    /// Returns the test notification token returned by Apple.
    pub async fn request_apple_test_notification(
        &self,
        sandbox: bool,
    ) -> Result<String, ServerError> {
        self.iap_repository
            .request_apple_test_notification(sandbox)
            .await
    }
}

impl IapUtil {
    /// Builds the util from the Apple credentials and Google service account
    /// in `ctx`.
    pub async fn from_context(
        ctx: &dyn IapCtxView,
        application_id: impl Into<String>,
        aud_claim: impl Into<String>,
    ) -> Result<Self, ServerError> {
        Self::from_values(
            application_id,
            aud_claim,
            ctx.apple_api_key(),
            ctx.apple_key_id(),
            ctx.apple_issuer_id(),
            ctx.google_workload_identity_audience(),
            ctx.google_service_account(),
        )
        .await
    }

    pub async fn from_values(
        application_id: impl Into<String>,
        expected_aud: impl Into<String>,
        apple_api_key: &str,
        apple_key_id: &str,
        apple_issuer_id: &str,
        google_workload_identity_audience: &str,
        google_service_account: &str,
    ) -> Result<Self, ServerError> {
        Ok(Self {
            iap_repository: DefaultIapRepository::new(
                application_id,
                expected_aud,
                apple_api_key,
                apple_key_id,
                apple_issuer_id,
                google_workload_identity_audience,
                google_service_account,
            )
            .await?,
        })
    }

    /// Builds the util for an app that is on Google Play only, which has no
    /// App Store credentials. A call that needs the App Store (a purchase with
    /// an `AppStoreTransactionId`, an Apple notification) fails with
    /// `AppStoreNotConfigured`.
    pub async fn for_google_play(
        application_id: impl Into<String>,
        expected_aud: impl Into<String>,
        google_workload_identity_audience: &str,
        google_service_account: &str,
    ) -> Self {
        Self {
            iap_repository: DefaultIapRepository::new_google_play(
                application_id,
                expected_aud,
                google_workload_identity_audience,
                google_service_account,
            )
            .await,
        }
    }
}
