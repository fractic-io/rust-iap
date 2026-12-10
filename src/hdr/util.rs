use fractic_server_error::ServerError;

use crate::internal::{
    cfg::config::IapConfig,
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
/// Play. A call that needs a store the util was built without fails with
/// `StoreNotConfigured`.
pub struct IapUtil {
    iap_repository: DefaultIapRepository,
}

impl IapUtil {
    /// Fails with `AppStoreServerApiKeyInvalid` when the App Store API key is
    /// not an EC private key in PEM.
    pub async fn new(config: IapConfig) -> Result<Self, ServerError> {
        Ok(Self {
            iap_repository: DefaultIapRepository::new(config).await?,
        })
    }

    /// Verify the authenticity of a purchase, and return the purchase details retrieved
    /// from the respective platform's API, abstracted into a platform-generic struct.
    ///
    /// If 'include_price_info' is true, the price and currency information will
    /// also be populated. For Google Play purchases, this requires an
    /// additional callout.
    ///
    /// The store refuses a purchase with one of three errors, all of which
    /// answer the client as unauthorized: `PurchaseNotFound` when it has no
    /// such purchase, `PurchaseOfAnotherProduct` when the purchase is not of
    /// `product_id` in this application, and `NotActive` when it unlocks
    /// nothing now (see `IapDetails::is_active`). Any other error means the
    /// store could not be asked, which says nothing about the purchase, and
    /// none of those answers as unauthorized.
    ///
    /// A subscription is reported as it stands now, whichever of its
    /// transactions `purchase_id` names: `product_id` is checked against the
    /// product it has after an upgrade, and `SubscriptionDetails` names its
    /// last paid period.
    ///
    /// A purchase made in the store's test environment (App Store sandbox or
    /// TestFlight, a Google Play license tester) is verified like any other
    /// and reported with `is_sandbox`. Whether it grants anything is the
    /// caller's decision.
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
