use async_trait::async_trait;
use fractic_server_error::ServerError;

use crate::internal::{
    cfg::config::{AppStoreConfig, GooglePlayConfig, IapConfig},
    rsc::iap::data::{
        datasources::{
            app_store_server_api_datasource::{
                AppStoreServerApiDatasource, AppStoreServerApiDatasourceImpl,
            },
            app_store_server_notification_datasource::{
                AppStoreServerNotificationDatasource, AppStoreServerNotificationDatasourceImpl,
            },
            google_cloud_rtdn_notification_datasource::{
                GoogleCloudRtdnNotificationDatasource, GoogleCloudRtdnNotificationDatasourceImpl,
            },
            google_play_developer_api_datasource::{
                GooglePlayDeveloperApiDatasource, GooglePlayDeveloperApiDatasourceImpl,
            },
        },
        models::{
            app_store_server_api::{self, jws_transaction_decoded_payload_model as at},
            app_store_server_notifications::response_body_v2_decoded_payload_model as an,
            google_cloud_rtdn_notifications::developer_notification_model as gn,
            google_play_developer_api::{
                in_app_product_model as gi, product_purchase_model as gp,
                product_purchase_v2_model as gv, subscription_purchase_v2_model as gs,
            },
        },
    },
    rsc::iap::domain::repositories::iap_repository::{
        AppStoreServerApiInvalidResponse, GoogleCloudRtdnNotificationParseError,
        GooglePlayDeveloperApiInvalidResponse, NotActive, NotificationNotConfirmedByStore,
        PurchaseOfAnotherProduct, StoreNotConfigured,
    },
    rsc::iap::domain::{
        entities::{
            iap_details::{
                ConsumableDetails, IapDetails, IapTypeSpecificDetails, MaybeKnown,
                NonConsumableDetails, PriceInfo, SubscriptionDetails,
            },
            iap_product_id::{
                private::{_ProductIdType, IapProductId},
                IapConsumableId, IapNonConsumableId, IapSubscriptionId,
            },
            iap_purchase_id::IapPurchaseId,
            iap_update_notification::{
                IapUpdateNotification, NotificationDetails, SubscriptionEndReason,
            },
        },
        repositories::iap_repository::{IapRepository, TypedProductId},
    },
};

use MaybeKnown::*;

pub(crate) struct IapRepositoryImpl<
    DS1 = AppStoreServerApiDatasourceImpl,           // Default.
    DS2 = AppStoreServerNotificationDatasourceImpl,  // Default.
    DS3 = GooglePlayDeveloperApiDatasourceImpl,      // Default.
    DS4 = GoogleCloudRtdnNotificationDatasourceImpl, // Default.
> where
    DS1: AppStoreServerApiDatasource,
    DS2: AppStoreServerNotificationDatasource,
    DS3: GooglePlayDeveloperApiDatasource,
    DS4: GoogleCloudRtdnNotificationDatasource,
{
    app_store: Option<ConfiguredAppStore<DS1, DS2>>,
    google_play: Option<ConfiguredGooglePlay<DS3, DS4>>,
}

struct ConfiguredAppStore<
    DS1 = AppStoreServerApiDatasourceImpl,
    DS2 = AppStoreServerNotificationDatasourceImpl,
> {
    bundle_id: String,
    server_api_datasource: DS1,
    notification_datasource: DS2,
}

struct ConfiguredGooglePlay<
    DS3 = GooglePlayDeveloperApiDatasourceImpl,
    DS4 = GoogleCloudRtdnNotificationDatasourceImpl,
> {
    package_name: String,
    developer_api_datasource: DS3,
    rtdn_notification_datasource: DS4,
}

#[async_trait]
impl<DS1, DS2, DS3, DS4> IapRepository for IapRepositoryImpl<DS1, DS2, DS3, DS4>
where
    DS1: AppStoreServerApiDatasource,
    DS2: AppStoreServerNotificationDatasource,
    DS3: GooglePlayDeveloperApiDatasource,
    DS4: GoogleCloudRtdnNotificationDatasource,
{
    async fn verify_and_get_details<T: TypedProductId>(
        &self,
        product_id: T,
        purchase_id: IapPurchaseId,
        include_price_info: bool,
    ) -> Result<IapDetails<T::DetailsType>, ServerError> {
        let iap_details = match &purchase_id {
            IapPurchaseId::AppStoreTransactionId(transaction_id) => {
                let app_store = self.app_store("verify_and_get_details")?;
                let m = app_store
                    .server_api_datasource
                    .get_transaction_info(transaction_id)
                    .await?;
                // A subscription is what its most recent transaction says,
                // whichever of its transactions the caller holds: an earlier
                // one stays unrevoked after a renewal, an upgrade or the end
                // of the subscription.
                let m = match T::product_type() {
                    _ProductIdType::Subscription => {
                        app_store_subscription(
                            &app_store.server_api_datasource,
                            &m,
                            &an::SubscriptionStatus::ALL,
                        )
                        .await?
                    }
                    _ProductIdType::Consumable | _ProductIdType::NonConsumable => m,
                };
                m.ensure_purchase_of(&app_store.bundle_id, product_id.sku())?;
                IapDetails::from_apple_transaction::<T>(m, include_price_info)?
            }
            IapPurchaseId::GooglePlayPurchaseToken(token) => {
                let google_play = self.google_play("verify_and_get_details")?;
                match T::product_type() {
                    _ProductIdType::Consumable | _ProductIdType::NonConsumable => {
                        let m = google_play
                            .developer_api_datasource
                            .get_product_purchase(
                                &google_play.package_name,
                                product_id.sku(),
                                token,
                            )
                            .await?;
                        m.ensure_purchase_of(product_id.sku())?;
                        let p = if include_price_info {
                            Some(
                                google_play
                                    .developer_api_datasource
                                    .get_in_app_product(&google_play.package_name, product_id.sku())
                                    .await?,
                            )
                        } else {
                            None
                        };
                        IapDetails::from_google_product_purchase::<T>(purchase_id, m, p)?
                    }
                    _ProductIdType::Subscription => {
                        let m = google_play
                            .developer_api_datasource
                            .get_subscription_purchase_v2(&google_play.package_name, token)
                            .await?
                            .narrowed_to(product_id.sku())?;
                        // Price info not available for subscriptions.
                        //
                        // This would technically be possible with the
                        // monetization.subscriptions API, but would be quite
                        // complex as it requires determining which base plan is
                        // purchased.
                        let p = None;
                        IapDetails::from_google_subscription_purchase::<T>(purchase_id, m, p)?
                    }
                }
            }
        };
        if !iap_details.is_active {
            return Err(NotActive::new());
        }
        Ok(iap_details)
    }

    async fn consume(
        &self,
        product_id: IapConsumableId,
        purchase_id: IapPurchaseId,
    ) -> Result<(), ServerError> {
        match purchase_id {
            IapPurchaseId::GooglePlayPurchaseToken(token) => {
                let google_play = self.google_play("consume")?;
                google_play
                    .developer_api_datasource
                    .consume_product_purchase(&google_play.package_name, product_id.sku(), &token)
                    .await
            }
            _ => Ok(()),
        }
    }

    async fn parse_apple_notification(
        &self,
        body: &str,
    ) -> Result<IapUpdateNotification, ServerError> {
        let app_store = self.app_store("parse_apple_notification")?;
        let (notification, transaction_info, _subscription_renewal_info) = app_store
            .notification_datasource
            .parse_notification(body)
            .await?;
        Ok(IapUpdateNotification {
            notification_id: notification.notification_uuid.clone(),
            time: notification.signed_date,
            details: NotificationDetails::from_apple_notification(
                notification,
                transaction_info,
                &app_store.server_api_datasource,
            )
            .await?,
        })
    }

    async fn parse_google_notification(
        &self,
        authorization_header: &str,
        body: &str,
    ) -> Result<IapUpdateNotification, ServerError> {
        let google_play = self.google_play("parse_google_notification")?;
        let (wrapper, notification) = google_play
            .rtdn_notification_datasource
            .parse_notification(authorization_header, body)
            .await?;
        let application_id = notification.package_name.clone();
        let details = if notification.test_notification.is_some() {
            NotificationDetails::Test
        } else if let Some(subscription_notification) = notification.subscription_notification {
            NotificationDetails::from_google_subscription_notification(
                subscription_notification,
                application_id,
                &google_play.developer_api_datasource,
            )
            .await?
        } else if let Some(voided_purchase_notification) = notification.voided_purchase_notification
        {
            NotificationDetails::from_google_voided_purchase_notification(
                voided_purchase_notification,
                application_id,
                &google_play.developer_api_datasource,
            )
            .await?
        } else if notification.one_time_product_notification.is_some() {
            NotificationDetails::Other
        } else {
            return Err(GoogleCloudRtdnNotificationParseError::new(
                "notification did not have one of the recognized types (subscription, one-time purchase, voided purchase, or test)",
            ));
        };
        Ok(IapUpdateNotification {
            notification_id: wrapper.message.message_id,
            time: notification.event_time_millis,
            details,
        })
    }

    async fn request_apple_test_notification(&self, sandbox: bool) -> Result<String, ServerError> {
        self.app_store("request_apple_test_notification")?
            .server_api_datasource
            .request_test_notification(sandbox)
            .await
    }
}

impl<DS1, DS2, DS3, DS4> IapRepositoryImpl<DS1, DS2, DS3, DS4>
where
    DS1: AppStoreServerApiDatasource,
    DS2: AppStoreServerNotificationDatasource,
    DS3: GooglePlayDeveloperApiDatasource,
    DS4: GoogleCloudRtdnNotificationDatasource,
{
    fn app_store(&self, operation: &str) -> Result<&ConfiguredAppStore<DS1, DS2>, ServerError> {
        self.app_store
            .as_ref()
            .ok_or_else(|| StoreNotConfigured::new("the App Store", operation))
    }

    fn google_play(&self, operation: &str) -> Result<&ConfiguredGooglePlay<DS3, DS4>, ServerError> {
        self.google_play
            .as_ref()
            .ok_or_else(|| StoreNotConfigured::new("Google Play", operation))
    }
}

impl IapRepositoryImpl {
    pub(crate) async fn new(config: IapConfig) -> Result<Self, ServerError> {
        Ok(Self {
            app_store: config.app_store.map(ConfiguredAppStore::new).transpose()?,
            google_play: match config.google_play {
                Some(c) => Some(ConfiguredGooglePlay::new(c).await),
                None => None,
            },
        })
    }
}

impl ConfiguredAppStore {
    fn new(config: AppStoreConfig) -> Result<Self, ServerError> {
        Ok(Self {
            server_api_datasource: AppStoreServerApiDatasourceImpl::new(
                &config.api_key,
                &config.key_id,
                &config.issuer_id,
                &config.bundle_id,
            )?,
            notification_datasource: AppStoreServerNotificationDatasourceImpl,
            bundle_id: config.bundle_id,
        })
    }
}

impl ConfiguredGooglePlay {
    async fn new(config: GooglePlayConfig) -> Self {
        Self {
            developer_api_datasource: GooglePlayDeveloperApiDatasourceImpl::new(
                &config.workload_identity_audience,
                &config.service_account,
            )
            .await,
            rtdn_notification_datasource: GoogleCloudRtdnNotificationDatasourceImpl::new(
                config.rtdn_audience,
            ),
            package_name: config.package_name,
        }
    }
}

impl<U: IapTypeSpecificDetails> IapDetails<U> {
    fn from_apple_transaction<T: TypedProductId<DetailsType = U>>(
        m: at::JwsTransactionDecodedPayloadModel,
        include_price_info: bool,
    ) -> Result<Self, ServerError> {
        Ok(IapDetails {
            cannonical_id: IapPurchaseId::AppStoreTransactionId(m.original_transaction_id.clone()),
            // NOTE: For subscriptions, we should also check the expiry date,
            // which `app_store_subscription` moved to the end of a grace
            // period. This field is only present for subscriptions, so assume
            // true if it is not present (its presence for subscriptions is
            // validated by subscription-specific parsing logic later on).
            is_active: m.revocation_date.is_none()
                && m.revocation_reason.is_none()
                && m.expires_date
                    .map(|expiry| expiry > chrono::Utc::now())
                    .unwrap_or(true),
            is_sandbox: m.environment == app_store_server_api::common::Environment::Sandbox,
            is_finalized_by_client: Unknown,
            purchase_time: m.purchase_date,
            region_iso3166_alpha_3: m.storefront.clone(), // Already in ISO 3166-1 alpha-3 format.
            price_info: if include_price_info {
                Some(PriceInfo {
                    price_micros: m.price.ok_or_else(|| {
                        AppStoreServerApiInvalidResponse::new(
                            "transaction did not contain price info",
                        )
                    })? * 1000,
                    currency_iso_4217: m.currency.clone().ok_or_else(|| {
                        AppStoreServerApiInvalidResponse::new(
                            "transaction did not contain currency info",
                        )
                    })?, // Already in ISO 4217 format.
                })
            } else {
                None
            },
            type_specific_details: T::extract_details_from_apple_transaction(&m)?,
        })
    }

    fn from_google_product_purchase<T: TypedProductId<DetailsType = U>>(
        purchase_id: IapPurchaseId,
        m: gp::ProductPurchaseModel,
        p: Option<gi::InAppProductModel>,
    ) -> Result<Self, ServerError> {
        Ok(IapDetails {
            cannonical_id: purchase_id,
            is_active: m.purchase_state == gp::PurchaseState::Purchased,
            is_sandbox: m.purchase_type == Some(gp::PurchaseType::Test),
            is_finalized_by_client: Known(
                m.acknowledgement_state == gp::AcknowledgementState::Acknowledged,
            ),
            purchase_time: m.purchase_time_millis,
            region_iso3166_alpha_3: rust_iso3166::from_alpha2(&m.region_code)
                .ok_or_else(|| {
                    GooglePlayDeveloperApiInvalidResponse::new(&format!(
                        "invalid region code '{}'",
                        m.region_code.clone()
                    ))
                })?
                .alpha3
                .to_string(),
            price_info: p
                .as_ref()
                .map(|p| PriceInfo::from_google_in_app_product_model(p, &m.region_code))
                .transpose()?,
            type_specific_details: T::extract_details_from_google_product_purchase(&m)?,
        })
    }

    fn from_google_subscription_purchase<T: TypedProductId<DetailsType = U>>(
        purchase_id: IapPurchaseId,
        m: gs::SubscriptionPurchaseV2Model,
        p: Option<gi::InAppProductModel>,
    ) -> Result<Self, ServerError> {
        Ok(IapDetails {
            cannonical_id: purchase_id,
            is_active: m.is_entitled(),
            is_sandbox: m.test_purchase.is_some(),
            is_finalized_by_client: match m.acknowledgement_state {
                gs::AcknowledgementState::AcknowledgementStateAcknowledged => Known(true),
                gs::AcknowledgementState::AcknowledgementStatePending => Known(false),
                gs::AcknowledgementState::Unknown(_)
                | gs::AcknowledgementState::AcknowledgementStateUnspecified => Unknown,
            },
            purchase_time: m.start_time.ok_or_else(|| {
                GooglePlayDeveloperApiInvalidResponse::new("subscription did not have a start time")
            })?,
            region_iso3166_alpha_3: rust_iso3166::from_alpha2(&m.region_code)
                .ok_or_else(|| {
                    GooglePlayDeveloperApiInvalidResponse::new(&format!(
                        "invalid region code '{}'",
                        m.region_code.clone()
                    ))
                })?
                .alpha3
                .to_string(),
            price_info: p
                .as_ref()
                .map(|p| PriceInfo::from_google_in_app_product_model(p, &m.region_code))
                .transpose()?,
            type_specific_details: T::extract_details_from_google_subscription_purchase(&m)?,
        })
    }
}

impl PriceInfo {
    fn from_google_in_app_product_model(
        p: &gi::InAppProductModel,
        region_code: &str,
    ) -> Result<Self, ServerError> {
        let details = p.prices.get(region_code).ok_or_else(|| {
            GooglePlayDeveloperApiInvalidResponse::new(&format!(
                "region code '{}' not found in product prices",
                region_code
            ))
        })?;
        Ok(Self {
            price_micros: details.price_micros.parse::<i64>().map_err(|e| {
                GooglePlayDeveloperApiInvalidResponse::with_debug(
                    "price micros could not be parsed",
                    &e,
                )
            })?,
            currency_iso_4217: details.currency.clone(),
        })
    }
}

impl TypedProductId for IapNonConsumableId {
    type DetailsType = NonConsumableDetails;

    fn extract_details_from_apple_transaction(
        _m: &at::JwsTransactionDecodedPayloadModel,
    ) -> Result<Self::DetailsType, ServerError> {
        Ok(NonConsumableDetails {})
    }

    fn extract_details_from_google_product_purchase(
        _m: &gp::ProductPurchaseModel,
    ) -> Result<Self::DetailsType, ServerError> {
        Ok(NonConsumableDetails {})
    }

    fn extract_details_from_google_subscription_purchase(
        _m: &gs::SubscriptionPurchaseV2Model,
    ) -> Result<Self::DetailsType, ServerError> {
        unreachable!()
    }
}

impl TypedProductId for IapConsumableId {
    type DetailsType = ConsumableDetails;

    fn extract_details_from_apple_transaction(
        m: &at::JwsTransactionDecodedPayloadModel,
    ) -> Result<Self::DetailsType, ServerError> {
        Ok(ConsumableDetails {
            is_consumed: Unknown,
            quantity: m.quantity.map(|q| q as i64).unwrap_or(1),
        })
    }

    fn extract_details_from_google_product_purchase(
        m: &gp::ProductPurchaseModel,
    ) -> Result<Self::DetailsType, ServerError> {
        Ok(ConsumableDetails {
            is_consumed: Known(m.consumption_state == gp::ConsumptionState::Consumed),
            quantity: m.quantity.map(|q| q as i64).unwrap_or(1),
        })
    }

    fn extract_details_from_google_subscription_purchase(
        _m: &gs::SubscriptionPurchaseV2Model,
    ) -> Result<Self::DetailsType, ServerError> {
        unreachable!()
    }
}

impl TypedProductId for IapSubscriptionId {
    type DetailsType = SubscriptionDetails;

    fn extract_details_from_apple_transaction(
        m: &at::JwsTransactionDecodedPayloadModel,
    ) -> Result<Self::DetailsType, ServerError> {
        Ok(SubscriptionDetails {
            expiration_time: m.expires_date.ok_or_else(|| {
                AppStoreServerApiInvalidResponse::new(
                    "subscription's transaction info did not contain expiration date",
                )
            })?,
            // The App Store makes a transaction only for a period that was
            // paid for.
            paid_period_id: Some(m.transaction_id.clone()),
            replaced_purchase_id: None,
        })
    }

    fn extract_details_from_google_product_purchase(
        _m: &gp::ProductPurchaseModel,
    ) -> Result<Self::DetailsType, ServerError> {
        unreachable!()
    }

    fn extract_details_from_google_subscription_purchase(
        m: &gs::SubscriptionPurchaseV2Model,
    ) -> Result<Self::DetailsType, ServerError> {
        let line_item = m
            .line_items
            .iter()
            .max_by_key(|li| li.expiry_time)
            .ok_or_else(|| {
                GooglePlayDeveloperApiInvalidResponse::new(
                    "subscription did not have any line items",
                )
            })?;
        Ok(SubscriptionDetails {
            expiration_time: line_item.expiry_time,
            paid_period_id: line_item
                .latest_successful_order_id
                .clone()
                .or_else(|| m.latest_paid_order_id()),
            replaced_purchase_id: m
                .linked_purchase_token
                .clone()
                .map(IapPurchaseId::GooglePlayPurchaseToken),
        })
    }
}

impl NotificationDetails {
    /// A notification only says that something happened to a purchase. What
    /// happened is read from the store itself, and a notification the store's
    /// record does not bear out is rejected.
    async fn from_apple_notification<T: AppStoreServerApiDatasource>(
        notification: an::ResponseBodyV2DecodedPayloadModel,
        reported_transaction: Option<at::JwsTransactionDecodedPayloadModel>,
        app_store_server_api_datasource: &T,
    ) -> Result<Self, ServerError> {
        use an::SubscriptionStatus::*;

        let expected_data_missing_err = || {
            Err(AppStoreServerApiInvalidResponse::new(&format!(
                "notification type {:?} did not contain expected data",
                notification.notification_type
            )))
        };
        Ok(
            match (&notification.notification_type, &notification.subtype) {
                (an::NotificationType::Test, _) => NotificationDetails::Test,

                (an::NotificationType::Subscribed, _) => {
                    let (Some(data), Some(reported)) = (notification.data, reported_transaction)
                    else {
                        return expected_data_missing_err();
                    };
                    let latest = app_store_subscription(
                        app_store_server_api_datasource,
                        &reported,
                        &[Active, BillingGracePeriod],
                    )
                    .await?;
                    NotificationDetails::SubscriptionStarted {
                        application_id: data.bundle_id,
                        product_id: IapSubscriptionId(latest.product_id.clone()),
                        purchase_id: IapPurchaseId::AppStoreTransactionId(
                            latest.original_transaction_id.clone(),
                        ),
                        details: IapDetails::from_apple_transaction::<IapSubscriptionId>(
                            latest, false,
                        )?,
                    }
                }

                // An upgrade takes effect at once, with a new transaction of
                // the new product. A downgrade waits for the next renewal.
                (an::NotificationType::DidRenew, _)
                | (
                    an::NotificationType::DidFailToRenew,
                    Some(an::NotificationSubtype::GracePeriod),
                )
                | (
                    an::NotificationType::DidChangeRenewalPref,
                    Some(an::NotificationSubtype::Upgrade),
                )
                | (an::NotificationType::RefundReversed, _)
                | (an::NotificationType::RenewalExtended, _) => {
                    let (Some(data), Some(reported)) = (notification.data, reported_transaction)
                    else {
                        return expected_data_missing_err();
                    };
                    let is_refund_reversal =
                        notification.notification_type == an::NotificationType::RefundReversed;
                    // A refund of a one-time purchase can be reversed as well,
                    // but this crate reports nothing that restores one.
                    if is_refund_reversal
                        && !matches!(
                            reported.transaction_type,
                            at::TransactionType::AutoRenewableSubscription
                        )
                    {
                        return Ok(NotificationDetails::Other);
                    }
                    if notification.notification_type == an::NotificationType::DidRenew {
                        app_store_transaction(app_store_server_api_datasource, &reported).await?;
                    }
                    // A reversed refund restores a period that may have
                    // ended since; only a still revoked subscription denies it.
                    let expected: &[an::SubscriptionStatus] = if is_refund_reversal {
                        &[Active, BillingGracePeriod, BillingRetry, Expired]
                    } else {
                        &[Active, BillingGracePeriod]
                    };
                    let latest = app_store_subscription(
                        app_store_server_api_datasource,
                        &reported,
                        expected,
                    )
                    .await?;
                    NotificationDetails::SubscriptionExpiryChanged {
                        application_id: data.bundle_id,
                        product_id: IapSubscriptionId(latest.product_id.clone()),
                        purchase_id: IapPurchaseId::AppStoreTransactionId(
                            latest.original_transaction_id.clone(),
                        ),
                        details: IapDetails::from_apple_transaction::<IapSubscriptionId>(
                            latest, false,
                        )?,
                    }
                }

                (an::NotificationType::DidFailToRenew, _)
                | (an::NotificationType::Expired, _)
                | (an::NotificationType::GracePeriodExpired, _) => {
                    let (Some(data), Some(reported)) = (notification.data, reported_transaction)
                    else {
                        return expected_data_missing_err();
                    };
                    let latest = app_store_subscription(
                        app_store_server_api_datasource,
                        &reported,
                        &[Expired, BillingRetry, Revoked],
                    )
                    .await?;
                    NotificationDetails::SubscriptionEnded {
                        application_id: data.bundle_id,
                        product_id: IapSubscriptionId(latest.product_id.clone()),
                        purchase_id: IapPurchaseId::AppStoreTransactionId(
                            latest.original_transaction_id.clone(),
                        ),
                        details: IapDetails::from_apple_transaction::<IapSubscriptionId>(
                            latest, false,
                        )?,
                        reason: if notification.notification_type
                            == an::NotificationType::GracePeriodExpired
                            || notification.subtype == Some(an::NotificationSubtype::BillingRetry)
                        {
                            SubscriptionEndReason::FailedToRenew
                        } else if notification.subtype == Some(an::NotificationSubtype::Voluntary) {
                            SubscriptionEndReason::Cancelled { details: None }
                        } else if notification.subtype
                            == Some(an::NotificationSubtype::PriceIncrease)
                        {
                            SubscriptionEndReason::DeclinedPriceIncrease
                        } else {
                            SubscriptionEndReason::Unknown
                        },
                    }
                }

                (an::NotificationType::Refund, _) | (an::NotificationType::Revoke, _) => {
                    let (Some(data), Some(reported)) = (notification.data, reported_transaction)
                    else {
                        return expected_data_missing_err();
                    };
                    let transaction_info =
                        app_store_transaction(app_store_server_api_datasource, &reported).await?;
                    if transaction_info.revocation_date.is_none() {
                        return Err(NotificationNotConfirmedByStore::new(
                            "transaction is not revoked",
                        ));
                    }
                    match transaction_info.transaction_type {
                        at::TransactionType::NonConsumable => {
                            NotificationDetails::NonConsumableVoided {
                                application_id: data.bundle_id,
                                product_id: IapNonConsumableId(transaction_info.product_id.clone()),
                                purchase_id: IapPurchaseId::AppStoreTransactionId(
                                    transaction_info.original_transaction_id.clone(),
                                ),
                                reason: Some(format!("{:?}", transaction_info.revocation_reason)),
                                details: IapDetails::from_apple_transaction::<IapNonConsumableId>(
                                    transaction_info,
                                    false,
                                )?,
                                is_refunded: notification.notification_type
                                    == an::NotificationType::Refund,
                            }
                        }
                        at::TransactionType::Consumable => NotificationDetails::ConsumableVoided {
                            application_id: data.bundle_id,
                            product_id: IapConsumableId(transaction_info.product_id.clone()),
                            purchase_id: IapPurchaseId::AppStoreTransactionId(
                                transaction_info.original_transaction_id.clone(),
                            ),
                            reason: Some(format!("{:?}", transaction_info.revocation_reason)),
                            details: IapDetails::from_apple_transaction::<IapConsumableId>(
                                transaction_info,
                                false,
                            )?,
                            is_refunded: notification.notification_type
                                == an::NotificationType::Refund,
                        },
                        _ => {
                            let latest = app_store_subscription(
                                app_store_server_api_datasource,
                                &transaction_info,
                                &an::SubscriptionStatus::ALL,
                            )
                            .await?;
                            let application_id = data.bundle_id;
                            let product_id = IapSubscriptionId(latest.product_id.clone());
                            let purchase_id = IapPurchaseId::AppStoreTransactionId(
                                latest.original_transaction_id.clone(),
                            );
                            let details = IapDetails::from_apple_transaction::<IapSubscriptionId>(
                                latest, false,
                            )?;
                            // The refund of an earlier period leaves a
                            // subscription that has renewed since as it is.
                            if details.is_active {
                                NotificationDetails::SubscriptionExpiryChanged {
                                    application_id,
                                    product_id,
                                    purchase_id,
                                    details,
                                }
                            } else {
                                NotificationDetails::SubscriptionEnded {
                                    application_id,
                                    product_id,
                                    purchase_id,
                                    details,
                                    reason: SubscriptionEndReason::Voided {
                                        is_refunded: notification.notification_type
                                            == an::NotificationType::Refund,
                                    },
                                }
                            }
                        }
                    }
                }

                // Changes that do not affect validity or expiry.
                (an::NotificationType::DidChangeRenewalPref, _)
                | (an::NotificationType::DidChangeRenewalStatus, _)
                | (an::NotificationType::OfferRedeemed, _)
                | (an::NotificationType::PriceIncrease, _)
                | (an::NotificationType::RefundDeclined, _)
                | (an::NotificationType::RenewalExtension, _)
                | (an::NotificationType::ExternalPurchaseToken, _)
                | (an::NotificationType::OneTimeCharge, _)
                | (an::NotificationType::ConsumptionRequest, _)
                | (an::NotificationType::Unknown(_), _) => NotificationDetails::Other,
            },
        )
    }

    async fn from_google_subscription_notification<T: GooglePlayDeveloperApiDatasource>(
        notification: gn::SubscriptionNotification,
        application_id: String,
        google_play_developer_api_datasource: &T,
    ) -> Result<Self, ServerError> {
        let api_data = google_play_developer_api_datasource
            .get_subscription_purchase_v2(&application_id, &notification.purchase_token)
            .await?;
        let product_id = IapSubscriptionId(
            api_data
                .line_items
                .last()
                .ok_or_else(|| {
                    GooglePlayDeveloperApiInvalidResponse::new(
                        "subscription did not have any line items",
                    )
                })?
                .product_id
                .clone(),
        );
        let purchase_id = IapPurchaseId::GooglePlayPurchaseToken(notification.purchase_token);
        let (entitled, ended) = (api_data.is_entitled(), api_data.is_ended());
        let confirm = |confirmed: bool| {
            if confirmed {
                Ok(())
            } else {
                Err(NotificationNotConfirmedByStore::new(&format!(
                    "subscription is {:?}",
                    api_data.subscription_state
                )))
            }
        };
        match notification.notification_type {
            gn::SubscriptionNotificationType::SubscriptionRenewed
            | gn::SubscriptionNotificationType::SubscriptionRecovered
            | gn::SubscriptionNotificationType::SubscriptionInGracePeriod
            | gn::SubscriptionNotificationType::SubscriptionDeferred => confirm(entitled)?,
            gn::SubscriptionNotificationType::SubscriptionExpired
            | gn::SubscriptionNotificationType::SubscriptionRevoked
            | gn::SubscriptionNotificationType::SubscriptionPaused
            | gn::SubscriptionNotificationType::SubscriptionOnHold => confirm(ended)?,
            _ => {}
        }
        Ok(match notification.notification_type {
            gn::SubscriptionNotificationType::SubscriptionPurchased => {
                NotificationDetails::SubscriptionStarted {
                    application_id,
                    product_id,
                    purchase_id: purchase_id.clone(),
                    details: IapDetails::from_google_subscription_purchase::<IapSubscriptionId>(
                        purchase_id,
                        api_data,
                        None,
                    )?,
                }
            }

            gn::SubscriptionNotificationType::SubscriptionRenewed
            | gn::SubscriptionNotificationType::SubscriptionRecovered
            | gn::SubscriptionNotificationType::SubscriptionInGracePeriod
            | gn::SubscriptionNotificationType::SubscriptionDeferred => {
                NotificationDetails::SubscriptionExpiryChanged {
                    application_id,
                    product_id,
                    purchase_id: purchase_id.clone(),
                    details: IapDetails::from_google_subscription_purchase::<IapSubscriptionId>(
                        purchase_id,
                        api_data,
                        None,
                    )?,
                }
            }

            gn::SubscriptionNotificationType::SubscriptionExpired
            | gn::SubscriptionNotificationType::SubscriptionRevoked
            | gn::SubscriptionNotificationType::SubscriptionPaused
            | gn::SubscriptionNotificationType::SubscriptionOnHold => {
                let reason = if notification.notification_type
                    == gn::SubscriptionNotificationType::SubscriptionPaused
                {
                    SubscriptionEndReason::Paused
                } else if api_data
                    .canceled_state_context
                    .as_ref()
                    .map(|csc| csc.system_initiated_cancellation.is_some())
                    .unwrap_or(false)
                {
                    SubscriptionEndReason::FailedToRenew
                } else if api_data
                    .canceled_state_context
                    .as_ref()
                    .map(|csc| csc.user_initiated_cancellation.is_some())
                    .unwrap_or(false)
                {
                    SubscriptionEndReason::Cancelled {
                        details: Some(format!(
                            "{:?}",
                            api_data
                                .canceled_state_context
                                .as_ref()
                                .unwrap()
                                .user_initiated_cancellation
                                .as_ref()
                                .unwrap()
                        )),
                    }
                } else {
                    SubscriptionEndReason::Unknown
                };
                NotificationDetails::SubscriptionEnded {
                    application_id,
                    product_id,
                    purchase_id: purchase_id.clone(),
                    details: IapDetails::from_google_subscription_purchase::<IapSubscriptionId>(
                        purchase_id,
                        api_data,
                        None,
                    )?,
                    reason,
                }
            }

            // Perhaps counterintuitively, subscription cancellation and restart
            // events are not important as they do not affect subscription
            // expiry. After cancellation, the subscription will continue as
            // normal until the expiry date, at which point an expiry
            // notification is received and caught above.
            //
            // To continue the confusing naming, pausing should technically be
            // the same way, but pausing the subscription does not cause a
            // SubscriptionPaused event. Rather, it causes a
            // SubscriptionPauseScheduleChanged event, and the
            // SubscriptionPaused event indicates the start of the actual pause
            // period, which should not be ignored.
            //
            // Note on capturing cancellation reason:
            //   Since we fetch the full subscription information upon receiving
            //   an expiry event, we will be able to see cancellation reason at
            //   that point, so we don't need to capture it now.
            gn::SubscriptionNotificationType::SubscriptionRestarted
            | gn::SubscriptionNotificationType::SubscriptionCanceled => NotificationDetails::Other,

            // Changes that do not affect validity or expiry.
            gn::SubscriptionNotificationType::SubscriptionPriceChangeConfirmed
            | gn::SubscriptionNotificationType::SubscriptionPauseScheduleChanged
            | gn::SubscriptionNotificationType::SubscriptionPendingPurchaseCanceled => {
                NotificationDetails::Other
            }
        })
    }

    async fn from_google_voided_purchase_notification<T: GooglePlayDeveloperApiDatasource>(
        notification: gn::VoidedPurchaseNotification,
        application_id: String,
        google_play_developer_api_datasource: &T,
    ) -> Result<Self, ServerError> {
        Ok(match notification.product_type {
            gn::VoidedPurchaseProductType::ProductTypeOneTime => {
                let m = google_play_developer_api_datasource
                    .get_product_purchase_v2(&application_id, &notification.purchase_token)
                    .await?;
                if !m.is_voided() {
                    return Err(NotificationNotConfirmedByStore::new(&format!(
                        "purchase is {:?} and not refunded",
                        m.purchase_state_context.purchase_state
                    )));
                }
                // The purchase does not say whether the product is a consumable
                // or a non-consumable.
                NotificationDetails::UnknownOneTimePurchaseVoided {
                    application_id,
                    purchase_id: IapPurchaseId::GooglePlayPurchaseToken(
                        notification.purchase_token,
                    ),
                    is_refunded: notification.refund_type
                        == gn::VoidedPurchaseRefundType::RefundTypeFullRefund,
                    reason: None,
                }
            }
            gn::VoidedPurchaseProductType::ProductTypeSubscription => {
                let m = google_play_developer_api_datasource
                    .get_subscription_purchase_v2(&application_id, &notification.purchase_token)
                    .await?;
                if !m.is_ended() {
                    return Err(NotificationNotConfirmedByStore::new(&format!(
                        "subscription is {:?}",
                        m.subscription_state
                    )));
                }
                let purchase_id =
                    IapPurchaseId::GooglePlayPurchaseToken(notification.purchase_token);
                NotificationDetails::SubscriptionEnded {
                    application_id,
                    product_id: IapSubscriptionId(
                        m.line_items
                            .last()
                            .ok_or_else(|| {
                                GooglePlayDeveloperApiInvalidResponse::new(
                                    "subscription did not have any line items",
                                )
                            })?
                            .product_id
                            .clone(),
                    ),
                    purchase_id: purchase_id.clone(),
                    details: IapDetails::from_google_subscription_purchase::<IapSubscriptionId>(
                        purchase_id,
                        m,
                        None,
                    )?,
                    reason: SubscriptionEndReason::Voided {
                        is_refunded: notification.refund_type
                            == gn::VoidedPurchaseRefundType::RefundTypeFullRefund,
                    },
                }
            }
        })
    }
}

// Internal: What a purchase is of.
// ----------------------------------------------------------------------------

impl at::JwsTransactionDecodedPayloadModel {
    fn ensure_purchase_of(&self, bundle_id: &str, sku: &str) -> Result<(), ServerError> {
        if self.bundle_id != bundle_id || self.product_id != sku {
            return Err(PurchaseOfAnotherProduct::new(&format!(
                "'{}' of app '{}', not '{sku}' of app '{bundle_id}'",
                self.product_id, self.bundle_id
            )));
        }
        Ok(())
    }
}

impl gp::ProductPurchaseModel {
    /// Google answers only for the SKU in the request, and may leave the
    /// product id out of the answer.
    fn ensure_purchase_of(&self, sku: &str) -> Result<(), ServerError> {
        match &self.product_id {
            Some(product_id) if product_id != sku => Err(PurchaseOfAnotherProduct::new(&format!(
                "'{product_id}', not '{sku}'"
            ))),
            _ => Ok(()),
        }
    }
}

impl gs::SubscriptionPurchaseV2Model {
    /// The subscription with only its line items of `sku`, so that the state
    /// and expiry read from it are those of that product.
    fn narrowed_to(mut self, sku: &str) -> Result<Self, ServerError> {
        self.line_items.retain(|li| li.product_id == sku);
        if self.line_items.is_empty() {
            return Err(PurchaseOfAnotherProduct::new(&format!(
                "subscription has no line item of '{sku}'"
            )));
        }
        Ok(self)
    }
}

// Internal: What the store says.
// ----------------------------------------------------------------------------

/// The transaction a notification reports, as the App Store has it.
async fn app_store_transaction<T: AppStoreServerApiDatasource>(
    app_store_server_api_datasource: &T,
    reported: &at::JwsTransactionDecodedPayloadModel,
) -> Result<at::JwsTransactionDecodedPayloadModel, ServerError> {
    let transaction = app_store_server_api_datasource
        .get_transaction_info(&reported.transaction_id)
        .await?;
    if transaction.original_transaction_id != reported.original_transaction_id {
        return Err(NotificationNotConfirmedByStore::new(
            "transaction belongs to another purchase",
        ));
    }
    Ok(transaction)
}

/// The most recent transaction of the subscription that the transaction
/// `reported` belongs to, provided the App Store has the subscription in one
/// of the `expected` statuses. It expires when the subscriber's access does:
/// in a billing grace period at the end of that period, and in every status
/// without access (billing retry included) not later than now.
async fn app_store_subscription<T: AppStoreServerApiDatasource>(
    app_store_server_api_datasource: &T,
    reported: &at::JwsTransactionDecodedPayloadModel,
    expected: &[an::SubscriptionStatus],
) -> Result<at::JwsTransactionDecodedPayloadModel, ServerError> {
    let (status, mut latest, renewal_info) = app_store_server_api_datasource
        .get_subscription_status(&reported.original_transaction_id)
        .await?;
    if !expected.contains(&status) {
        return Err(NotificationNotConfirmedByStore::new(&format!(
            "subscription is {status:?}"
        )));
    }
    let now = chrono::Utc::now();
    latest.expires_date = match status {
        an::SubscriptionStatus::Active => latest.expires_date,
        an::SubscriptionStatus::BillingGracePeriod => renewal_info
            .and_then(|renewal_info| renewal_info.grace_period_expires_date)
            .or(latest.expires_date),
        an::SubscriptionStatus::Expired
        | an::SubscriptionStatus::BillingRetry
        | an::SubscriptionStatus::Revoked => latest.expires_date.map(|expiry| expiry.min(now)),
    };
    Ok(latest)
}

impl gs::SubscriptionPurchaseV2Model {
    /// The order of the period the subscriber last paid for, from the field
    /// that names the latest order whether or not it was paid.
    fn latest_paid_order_id(&self) -> Option<String> {
        matches!(
            self.subscription_state,
            gs::SubscriptionState::SubscriptionStateActive
                | gs::SubscriptionState::SubscriptionStateCanceled
        )
        .then(|| self.latest_order_id.clone())
        .flatten()
    }

    fn expires_in_future(&self) -> bool {
        self.line_items
            .iter()
            .any(|li| li.expiry_time > chrono::Utc::now())
    }

    /// The subscriber has access now: what a renewal, a recovery, a grace
    /// period or a deferral leaves behind.
    fn is_entitled(&self) -> bool {
        matches!(
            self.subscription_state,
            gs::SubscriptionState::SubscriptionStateActive
                | gs::SubscriptionState::SubscriptionStateInGracePeriod
                | gs::SubscriptionState::SubscriptionStateCanceled
        ) && self.expires_in_future()
    }

    /// The subscriber has no access now: the subscription is paused or on
    /// hold, or everything in it has expired.
    fn is_ended(&self) -> bool {
        matches!(
            self.subscription_state,
            gs::SubscriptionState::SubscriptionStatePaused
                | gs::SubscriptionState::SubscriptionStateOnHold
        ) || !self.expires_in_future()
    }
}

impl gv::ProductPurchaseV2Model {
    /// Cancelled, or refunded in part. An absent `refundableQuantity` proves
    /// nothing, since Google leaves out a field it has no value for.
    fn is_voided(&self) -> bool {
        self.purchase_state_context.purchase_state == gv::PurchaseState::Cancelled
            || self
                .product_line_item
                .iter()
                .filter_map(|item| item.product_offer_details.as_ref())
                .any(|offer| {
                    offer
                        .refundable_quantity
                        .is_some_and(|refundable| refundable < offer.quantity.unwrap_or(1))
                })
    }
}

// Tests.
// ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use base64::{prelude::BASE64_STANDARD, Engine as _};
    use chrono::{Duration, Utc};
    use serde_json::{json, Value};

    use crate::internal::rsc::iap::data::{
        datasources::app_store_server_api_datasource::AppStoreSubscription,
        models::{
            app_store_server_api::jws_renewal_info_decoded_payload_model::JwsRenewalInfoDecodedPayloadModel,
            google_cloud_rtdn_notifications::pub_sub_model::PubSubModel,
        },
    };

    use super::*;

    // Fakes: each answers with the JSON its store would send.
    // ------------------------------------------------------------------------

    fn parsed<T: serde::de::DeserializeOwned>(json: &Value) -> T {
        serde_json::from_value(json.clone()).unwrap()
    }

    /// What the App Store has on record.
    #[derive(Default)]
    struct AppStore {
        transactions: HashMap<&'static str, Value>,
        subscriptions: HashMap<&'static str, (an::SubscriptionStatus, Value)>,
        /// The end of the billing grace period of every subscription, in
        /// milliseconds.
        grace_period_expires: Option<i64>,
    }

    #[async_trait]
    impl AppStoreServerApiDatasource for AppStore {
        async fn get_transaction_info(
            &self,
            transaction_id: &str,
        ) -> Result<at::JwsTransactionDecodedPayloadModel, ServerError> {
            Ok(parsed(&self.transactions[transaction_id]))
        }

        async fn get_subscription_status(
            &self,
            original_transaction_id: &str,
        ) -> Result<AppStoreSubscription, ServerError> {
            let (status, latest) = &self.subscriptions[original_transaction_id];
            let renewal_info = self.grace_period_expires.map(|grace_period_expires| {
                parsed(&json!({
                    "autoRenewProductId": "product",
                    "autoRenewStatus": 1,
                    "environment": "Production",
                    "gracePeriodExpiresDate": grace_period_expires,
                    "isInBillingRetryPeriod": true,
                    "productId": "product",
                    "signedDate": Utc::now().timestamp_millis(),
                }))
            });
            Ok((*status, parsed(latest), renewal_info))
        }

        async fn request_test_notification(&self, _sandbox: bool) -> Result<String, ServerError> {
            unreachable!()
        }
    }

    /// The notification a caller posts, already decoded.
    struct AppleNotification {
        notification_type: &'static str,
        subtype: Option<&'static str>,
        transaction: Value,
    }

    #[async_trait]
    impl AppStoreServerNotificationDatasource for AppleNotification {
        async fn parse_notification(
            &self,
            _body: &str,
        ) -> Result<
            (
                an::ResponseBodyV2DecodedPayloadModel,
                Option<at::JwsTransactionDecodedPayloadModel>,
                Option<JwsRenewalInfoDecodedPayloadModel>,
            ),
            ServerError,
        > {
            Ok((
                parsed(&json!({
                    "notificationType": self.notification_type,
                    "subtype": self.subtype,
                    "data": { "bundleId": "app", "environment": "Production" },
                    "version": "2.0",
                    "signedDate": Utc::now().timestamp_millis(),
                    "notificationUUID": "uuid",
                })),
                Some(parsed(&self.transaction)),
                None,
            ))
        }
    }

    /// What Google Play has on record.
    #[derive(Default)]
    struct Play {
        subscription: Option<Value>,
        product: Option<Value>,
        product_v1: Option<Value>,
    }

    #[async_trait]
    impl GooglePlayDeveloperApiDatasource for Play {
        async fn get_product_purchase(
            &self,
            _package_name: &str,
            _product_id: &str,
            _token: &str,
        ) -> Result<gp::ProductPurchaseModel, ServerError> {
            Ok(parsed(self.product_v1.as_ref().unwrap()))
        }

        async fn get_product_purchase_v2(
            &self,
            _package_name: &str,
            _token: &str,
        ) -> Result<gv::ProductPurchaseV2Model, ServerError> {
            Ok(parsed(self.product.as_ref().unwrap()))
        }

        async fn get_subscription_purchase_v2(
            &self,
            _package_name: &str,
            _token: &str,
        ) -> Result<gs::SubscriptionPurchaseV2Model, ServerError> {
            Ok(parsed(self.subscription.as_ref().unwrap()))
        }

        async fn get_in_app_product(
            &self,
            _package_name: &str,
            _sku: &str,
        ) -> Result<gi::InAppProductModel, ServerError> {
            unreachable!()
        }

        async fn consume_product_purchase(
            &self,
            _package_name: &str,
            _product_id: &str,
            _token: &str,
        ) -> Result<(), ServerError> {
            unreachable!()
        }
    }

    /// The notification a caller posts, already decoded.
    struct GoogleNotification(Value);

    #[async_trait]
    impl GoogleCloudRtdnNotificationDatasource for GoogleNotification {
        async fn parse_notification(
            &self,
            _authorization_header: &str,
            _body: &str,
        ) -> Result<(PubSubModel, gn::DeveloperNotificationModel), ServerError> {
            let mut notification = json!({
                "version": "1.0",
                "packageName": "app",
                "eventTimeMillis": Utc::now().timestamp_millis().to_string(),
            });
            notification
                .as_object_mut()
                .unwrap()
                .extend(self.0.as_object().unwrap().clone());
            Ok((
                parsed(&json!({
                    "message": {
                        "data": BASE64_STANDARD.encode("{}"),
                        "messageId": "id",
                    },
                    "subscription": "subscription",
                })),
                parsed(&notification),
            ))
        }
    }

    type FakeRepository = IapRepositoryImpl<AppStore, AppleNotification, Play, GoogleNotification>;

    fn app_store(
        store: AppStore,
        notification: AppleNotification,
    ) -> Option<ConfiguredAppStore<AppStore, AppleNotification>> {
        Some(ConfiguredAppStore {
            bundle_id: "app".to_owned(),
            server_api_datasource: store,
            notification_datasource: notification,
        })
    }

    fn google_play(
        store: Play,
        notification: Value,
    ) -> Option<ConfiguredGooglePlay<Play, GoogleNotification>> {
        Some(ConfiguredGooglePlay {
            package_name: "app".to_owned(),
            developer_api_datasource: store,
            rtdn_notification_datasource: GoogleNotification(notification),
        })
    }

    fn apple_test_notification() -> AppleNotification {
        AppleNotification {
            notification_type: "TEST",
            subtype: None,
            transaction: json!({}),
        }
    }

    async fn apple(
        notification_type: &'static str,
        reported: Value,
        store: AppStore,
    ) -> Result<NotificationDetails, ServerError> {
        FakeRepository {
            app_store: app_store(
                store,
                AppleNotification {
                    notification_type,
                    subtype: None,
                    transaction: reported,
                },
            ),
            google_play: google_play(Play::default(), json!({})),
        }
        .parse_apple_notification("")
        .await
        .map(|notification| notification.details)
    }

    async fn google(notification: Value, store: Play) -> Result<NotificationDetails, ServerError> {
        FakeRepository {
            app_store: app_store(AppStore::default(), apple_test_notification()),
            google_play: google_play(store, notification),
        }
        .parse_google_notification("", "")
        .await
        .map(|notification| notification.details)
    }

    async fn verify<T: TypedProductId>(
        product_id: T,
        purchase_id: IapPurchaseId,
        store: AppStore,
        play: Play,
    ) -> Result<IapDetails<T::DetailsType>, ServerError> {
        FakeRepository {
            app_store: app_store(store, apple_test_notification()),
            google_play: google_play(play, json!({})),
        }
        .verify_and_get_details(product_id, purchase_id, false)
        .await
    }

    // Fixtures.
    // ------------------------------------------------------------------------

    fn millis(days_from_now: i64) -> i64 {
        (Utc::now() + Duration::days(days_from_now)).timestamp_millis()
    }

    /// An App Store transaction of purchase `1`; `extra` overrides fields.
    fn transaction(transaction_type: &str, id: &str, extra: Value) -> Value {
        let mut transaction = json!({
            "bundleId": "app",
            "environment": "Production",
            "originalTransactionId": "1",
            "productId": "product",
            "purchaseDate": millis(-40),
            "signedDate": millis(0),
            "storefront": "USA",
            "transactionId": id,
            "type": transaction_type,
        });
        transaction
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        transaction
    }

    fn subscription_period(id: &str, expires_in_days: i64) -> Value {
        transaction(
            "Auto-Renewable Subscription",
            id,
            json!({ "expiresDate": millis(expires_in_days) }),
        )
    }

    fn app_store_subscription_is(status: an::SubscriptionStatus, latest: Value) -> AppStore {
        AppStore {
            subscriptions: HashMap::from([("1", (status, latest.clone()))]),
            transactions: HashMap::from([("1", latest.clone()), ("2", latest)]),
            grace_period_expires: None,
        }
    }

    fn play_subscription(state: &str, expires_in_days: i64) -> Play {
        Play {
            subscription: Some(json!({
                "regionCode": "US",
                "lineItems": [{
                    "productId": "product",
                    "expiryTime": (Utc::now() + Duration::days(expires_in_days)).to_rfc3339(),
                }],
                "startTime": (Utc::now() - Duration::days(40)).to_rfc3339(),
                "subscriptionState": state,
                "latestOrderId": "order",
                "acknowledgementState": "ACKNOWLEDGEMENT_STATE_ACKNOWLEDGED",
            })),
            ..Default::default()
        }
    }

    fn play_subscription_notification(notification_type: u8) -> Value {
        json!({ "subscriptionNotification": {
            "version": "1.0",
            "notificationType": notification_type,
            "purchaseToken": "token",
            "subscriptionId": "product",
        }})
    }

    fn play_voided_notification(product_type: u8) -> Value {
        json!({ "voidedPurchaseNotification": {
            "purchaseToken": "token",
            "orderId": "order",
            "productType": product_type,
            "refundType": 1,
        }})
    }

    fn play_product(state: &str, offer: Value) -> Play {
        Play {
            product: Some(json!({
                "productLineItem": [{ "productId": "product", "productOfferDetails": offer }],
                "purchaseStateContext": { "purchaseState": state },
            })),
            ..Default::default()
        }
    }

    fn app_store_has(transaction: Value) -> AppStore {
        AppStore {
            transactions: HashMap::from([("1", transaction)]),
            ..Default::default()
        }
    }

    fn apple_purchase() -> IapPurchaseId {
        IapPurchaseId::AppStoreTransactionId("1".to_owned())
    }

    fn play_purchase() -> IapPurchaseId {
        IapPurchaseId::GooglePlayPurchaseToken("token".to_owned())
    }

    fn play_subscription_of(line_items: Value) -> Play {
        let mut play = play_subscription("SUBSCRIPTION_STATE_ACTIVE", 30);
        play.subscription.as_mut().unwrap()["lineItems"] = line_items;
        play
    }

    fn play_product_v1(product_id: &str) -> Play {
        Play {
            product_v1: Some(json!({
                "purchaseTimeMillis": millis(-1).to_string(),
                "purchaseState": 0,
                "consumptionState": 0,
                "orderId": "order",
                "acknowledgementState": 1,
                "productId": product_id,
                "regionCode": "US",
            })),
            ..Default::default()
        }
    }

    const EXPIRED: u8 = 13;
    const RENEWED: u8 = 2;
    const SUBSCRIPTION: u8 = 1;
    const ONE_TIME: u8 = 2;

    // App Store.
    // ------------------------------------------------------------------------

    #[tokio::test]
    async fn apple_refund_needs_a_revoked_transaction_at_the_store() {
        let reported = transaction(
            "Non-Consumable",
            "1",
            json!({ "revocationDate": millis(0) }),
        );
        let unrevoked = AppStore {
            transactions: HashMap::from([("1", transaction("Non-Consumable", "1", json!({})))]),
            ..Default::default()
        };
        assert!(apple("REFUND", reported.clone(), unrevoked).await.is_err());

        let revoked = AppStore {
            transactions: HashMap::from([("1", reported.clone())]),
            ..Default::default()
        };
        assert!(matches!(
            apple("REFUND", reported, revoked).await.unwrap(),
            NotificationDetails::NonConsumableVoided {
                is_refunded: true,
                ..
            }
        ));
    }

    #[tokio::test]
    async fn apple_refund_of_a_transaction_from_another_purchase_is_rejected() {
        let reported = transaction("Consumable", "2", json!({ "revocationDate": millis(0) }));
        let store = AppStore {
            transactions: HashMap::from([(
                "2",
                transaction(
                    "Consumable",
                    "2",
                    json!({ "originalTransactionId": "9", "revocationDate": millis(0) }),
                ),
            )]),
            ..Default::default()
        };
        assert!(apple("REFUND", reported, store).await.is_err());
    }

    #[tokio::test]
    async fn apple_expiry_needs_an_ended_subscription_at_the_store() {
        let reported = subscription_period("1", -1);
        for (status, accepted) in [
            (an::SubscriptionStatus::Active, false),
            (an::SubscriptionStatus::BillingGracePeriod, false),
            (an::SubscriptionStatus::Expired, true),
            (an::SubscriptionStatus::BillingRetry, true),
            (an::SubscriptionStatus::Revoked, true),
        ] {
            let latest = subscription_period("2", if accepted { -1 } else { 30 });
            let result = apple(
                "EXPIRED",
                reported.clone(),
                app_store_subscription_is(status, latest),
            )
            .await;
            assert_eq!(result.is_ok(), accepted, "{status:?}");
        }
    }

    #[tokio::test]
    async fn apple_subscription_is_what_its_latest_transaction_says() {
        let subscription = |id: &str| IapPurchaseId::AppStoreTransactionId(id.to_owned());
        let verify_subscription = |sku: &str, purchase_id: IapPurchaseId, store: AppStore| {
            verify(
                IapSubscriptionId(sku.to_owned()),
                purchase_id,
                store,
                Play::default(),
            )
        };
        // The first period has ended and stays unrevoked; the subscription
        // renewed as period 2.
        let renewed = || AppStore {
            subscriptions: HashMap::from([(
                "1",
                (an::SubscriptionStatus::Active, subscription_period("2", 30)),
            )]),
            transactions: HashMap::from([
                ("1", subscription_period("1", -1)),
                ("2", subscription_period("2", 30)),
            ]),
            grace_period_expires: None,
        };
        for held in ["1", "2"] {
            let details = verify_subscription("product", subscription(held), renewed())
                .await
                .unwrap();
            assert!(
                matches!(&details.cannonical_id, IapPurchaseId::AppStoreTransactionId(id) if id == "1")
            );
            assert_eq!(
                details.type_specific_details.paid_period_id.as_deref(),
                Some("2")
            );
            assert!(details.type_specific_details.expiration_time > Utc::now());
        }

        // After an upgrade the earlier transaction still has time left, but
        // the subscription is of the new product.
        let upgraded = || AppStore {
            subscriptions: HashMap::from([(
                "1",
                (
                    an::SubscriptionStatus::Active,
                    transaction(
                        "Auto-Renewable Subscription",
                        "2",
                        json!({ "productId": "premium", "expiresDate": millis(30) }),
                    ),
                ),
            )]),
            transactions: HashMap::from([(
                "1",
                transaction(
                    "Auto-Renewable Subscription",
                    "1",
                    json!({ "expiresDate": millis(20), "isUpgraded": true }),
                ),
            )]),
            grace_period_expires: None,
        };
        assert!(
            verify_subscription("product", subscription("1"), upgraded())
                .await
                .is_err()
        );
        assert!(
            verify_subscription("premium", subscription("1"), upgraded())
                .await
                .is_ok()
        );

        // Ended subscriptions unlock nothing, whatever the transaction held.
        for status in [
            an::SubscriptionStatus::Expired,
            an::SubscriptionStatus::BillingRetry,
        ] {
            let ended = app_store_subscription_is(status, subscription_period("2", -1));
            assert!(verify_subscription("product", subscription("1"), ended)
                .await
                .is_err());
        }
    }

    #[tokio::test]
    async fn apple_grace_period_keeps_the_subscription_active_until_it_ends() {
        let in_grace = || AppStore {
            grace_period_expires: Some(millis(6)),
            ..app_store_subscription_is(
                an::SubscriptionStatus::BillingGracePeriod,
                subscription_period("2", -1),
            )
        };
        let details = verify(
            IapSubscriptionId("product".to_owned()),
            apple_purchase(),
            in_grace(),
            Play::default(),
        )
        .await
        .unwrap();
        let expires_in = details.type_specific_details.expiration_time - Utc::now();
        assert!(expires_in > Duration::days(5), "{expires_in}");

        let notified = apple(
            "DID_FAIL_TO_RENEW",
            subscription_period("2", -1),
            in_grace(),
        )
        .await;
        // Without the grace-period subtype the notification reports an end,
        // which a subscription in grace does not bear out.
        assert!(notified.is_err());
    }

    #[tokio::test]
    async fn apple_upgrade_is_a_change_to_the_new_product() {
        let upgraded = AppStore {
            subscriptions: HashMap::from([(
                "1",
                (
                    an::SubscriptionStatus::Active,
                    transaction(
                        "Auto-Renewable Subscription",
                        "3",
                        json!({ "productId": "premium", "expiresDate": millis(30) }),
                    ),
                ),
            )]),
            ..Default::default()
        };
        let repository = FakeRepository {
            app_store: app_store(
                upgraded,
                AppleNotification {
                    notification_type: "DID_CHANGE_RENEWAL_PREF",
                    subtype: Some("UPGRADE"),
                    transaction: subscription_period("3", 30),
                },
            ),
            google_play: google_play(Play::default(), json!({})),
        };
        let details = repository
            .parse_apple_notification("")
            .await
            .unwrap()
            .details;
        let NotificationDetails::SubscriptionExpiryChanged {
            product_id,
            details,
            ..
        } = details
        else {
            panic!("{details:?}");
        };
        assert_eq!(product_id.0, "premium");
        assert_eq!(
            details.type_specific_details.paid_period_id.as_deref(),
            Some("3")
        );
    }

    #[tokio::test]
    async fn apple_refund_of_an_earlier_period_leaves_a_renewed_subscription_active() {
        let refunded_period = transaction(
            "Auto-Renewable Subscription",
            "1",
            json!({ "expiresDate": millis(-1), "revocationDate": millis(0) }),
        );
        let store = |status, latest: Value| AppStore {
            subscriptions: HashMap::from([("1", (status, latest))]),
            transactions: HashMap::from([("1", refunded_period.clone())]),
            grace_period_expires: None,
        };

        let renewed = store(an::SubscriptionStatus::Active, subscription_period("2", 30));
        assert!(matches!(
            apple("REFUND", refunded_period.clone(), renewed)
                .await
                .unwrap(),
            NotificationDetails::SubscriptionExpiryChanged { details, .. } if details.is_active
        ));

        let revoked = store(an::SubscriptionStatus::Revoked, refunded_period.clone());
        assert!(matches!(
            apple("REFUND", refunded_period.clone(), revoked)
                .await
                .unwrap(),
            NotificationDetails::SubscriptionEnded {
                reason: SubscriptionEndReason::Voided { is_refunded: true },
                details,
                ..
            } if !details.is_active
        ));
    }

    #[tokio::test]
    async fn apple_renewal_takes_the_expiry_from_the_store() {
        // The notification claims ten years; the store's latest period ends in 30 days.
        let reported = subscription_period("2", 3650);
        let latest = subscription_period("2", 30);
        let details = apple(
            "DID_RENEW",
            reported.clone(),
            app_store_subscription_is(an::SubscriptionStatus::Active, latest),
        )
        .await
        .unwrap();
        let NotificationDetails::SubscriptionExpiryChanged { details, .. } = details else {
            panic!("{details:?}");
        };
        assert_eq!(
            details.type_specific_details.paid_period_id.as_deref(),
            Some("2")
        );
        let expires_in = details.type_specific_details.expiration_time - Utc::now();
        assert!(expires_in < Duration::days(31), "{expires_in}");

        let ended = app_store_subscription_is(
            an::SubscriptionStatus::Expired,
            subscription_period("2", -1),
        );
        assert!(apple("DID_RENEW", reported, ended).await.is_err());
    }

    #[tokio::test]
    async fn apple_refund_reversal_needs_an_unrevoked_subscription_at_the_store() {
        let reported = subscription_period("1", -1);
        for (status, accepted) in [
            (an::SubscriptionStatus::Active, true),
            (an::SubscriptionStatus::BillingGracePeriod, true),
            (an::SubscriptionStatus::BillingRetry, true),
            (an::SubscriptionStatus::Expired, true),
            (an::SubscriptionStatus::Revoked, false),
        ] {
            let latest = subscription_period("1", -1);
            let result = apple(
                "REFUND_REVERSED",
                reported.clone(),
                app_store_subscription_is(status, latest),
            )
            .await;
            assert_eq!(result.is_ok(), accepted, "{status:?}");
        }

        for one_time in ["Consumable", "Non-Consumable"] {
            assert!(matches!(
                apple(
                    "REFUND_REVERSED",
                    transaction(one_time, "1", json!({})),
                    AppStore::default()
                )
                .await
                .unwrap(),
                NotificationDetails::Other
            ));
        }
    }

    #[tokio::test]
    async fn apple_purchase_unlocks_only_its_own_product() {
        let bought = || app_store_has(transaction("Non-Consumable", "1", json!({})));
        assert!(verify(
            IapNonConsumableId("product".to_owned()),
            apple_purchase(),
            bought(),
            Play::default()
        )
        .await
        .is_ok());
        assert!(verify(
            IapNonConsumableId("other".to_owned()),
            apple_purchase(),
            bought(),
            Play::default()
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn apple_purchase_in_another_app_is_rejected() {
        let store = app_store_has(transaction(
            "Non-Consumable",
            "1",
            json!({ "bundleId": "other-app" }),
        ));
        assert!(verify(
            IapNonConsumableId("product".to_owned()),
            apple_purchase(),
            store,
            Play::default()
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn apple_sandbox_purchase_is_accepted_and_reported() {
        let store = app_store_has(transaction(
            "Non-Consumable",
            "1",
            json!({ "environment": "Sandbox" }),
        ));
        let details = verify(
            IapNonConsumableId("product".to_owned()),
            apple_purchase(),
            store,
            Play::default(),
        )
        .await
        .unwrap();
        assert!(details.is_sandbox);
    }

    // Google Play.
    // ------------------------------------------------------------------------

    #[tokio::test]
    async fn google_subscription_unlocks_only_its_own_product() {
        let line_item = |product_id: &str, expires_in_days: i64| {
            json!({
                "productId": product_id,
                "expiryTime": (Utc::now() + Duration::days(expires_in_days)).to_rfc3339(),
            })
        };
        let subscribed = || play_subscription_of(json!([line_item("product", 30)]));
        assert!(verify(
            IapSubscriptionId("product".to_owned()),
            play_purchase(),
            AppStore::default(),
            subscribed()
        )
        .await
        .is_ok());
        assert!(verify(
            IapSubscriptionId("other".to_owned()),
            play_purchase(),
            AppStore::default(),
            subscribed()
        )
        .await
        .is_err());

        // The state and expiry are those of the requested product's line item.
        let mixed =
            || play_subscription_of(json!([line_item("product", -1), line_item("other", 30)]));
        assert!(verify(
            IapSubscriptionId("product".to_owned()),
            play_purchase(),
            AppStore::default(),
            mixed()
        )
        .await
        .is_err());
        let details = verify(
            IapSubscriptionId("other".to_owned()),
            play_purchase(),
            AppStore::default(),
            mixed(),
        )
        .await
        .unwrap();
        assert!(details.type_specific_details.expiration_time > Utc::now());
    }

    #[tokio::test]
    async fn google_subscription_names_its_paid_period_and_the_purchase_it_replaced() {
        let subscription = |state: &str, extra: Value| {
            let mut play = play_subscription(state, 30);
            let subscription = play.subscription.as_mut().unwrap();
            subscription["lineItems"][0]["latestSuccessfulOrderId"] = json!("paid");
            subscription
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            play
        };
        let verify_subscription = |play: Play| {
            verify(
                IapSubscriptionId("product".to_owned()),
                play_purchase(),
                AppStore::default(),
                play,
            )
        };

        // In a grace period the latest order is the unpaid one.
        let in_grace = subscription(
            "SUBSCRIPTION_STATE_IN_GRACE_PERIOD",
            json!({ "latestOrderId": "unpaid", "linkedPurchaseToken": "old-token" }),
        );
        let details = verify_subscription(in_grace)
            .await
            .unwrap()
            .type_specific_details;
        assert_eq!(details.paid_period_id.as_deref(), Some("paid"));
        assert!(matches!(
            details.replaced_purchase_id,
            Some(IapPurchaseId::GooglePlayPurchaseToken(token)) if token == "old-token"
        ));

        // Without the line item's order, the latest order counts only while
        // nothing is owed.
        for (state, paid_period_id) in [
            ("SUBSCRIPTION_STATE_ACTIVE", Some("order")),
            ("SUBSCRIPTION_STATE_IN_GRACE_PERIOD", None),
        ] {
            let mut play = play_subscription(state, 30);
            play.subscription.as_mut().unwrap()["latestOrderId"] = json!("order");
            let details = verify_subscription(play)
                .await
                .unwrap()
                .type_specific_details;
            assert_eq!(details.paid_period_id.as_deref(), paid_period_id, "{state}");
            assert!(details.replaced_purchase_id.is_none());
        }
    }

    #[tokio::test]
    async fn google_subscription_without_access_is_not_active() {
        for (state, expires_in_days, active) in [
            ("SUBSCRIPTION_STATE_ACTIVE", 30, true),
            ("SUBSCRIPTION_STATE_CANCELED", 30, true),
            ("SUBSCRIPTION_STATE_IN_GRACE_PERIOD", 3, true),
            ("SUBSCRIPTION_STATE_CANCELED", -1, false),
            ("SUBSCRIPTION_STATE_PAUSED", 30, false),
            ("SUBSCRIPTION_STATE_ON_HOLD", 30, false),
            ("SUBSCRIPTION_STATE_EXPIRED", -1, false),
            ("SUBSCRIPTION_STATE_PENDING", 30, false),
        ] {
            let result = verify(
                IapSubscriptionId("product".to_owned()),
                play_purchase(),
                AppStore::default(),
                play_subscription(state, expires_in_days),
            )
            .await;
            assert_eq!(result.is_ok(), active, "{state} {expires_in_days}");
        }
    }

    #[tokio::test]
    async fn google_product_unlocks_only_its_own_product() {
        assert!(verify(
            IapNonConsumableId("product".to_owned()),
            play_purchase(),
            AppStore::default(),
            play_product_v1("product")
        )
        .await
        .is_ok());
        assert!(verify(
            IapNonConsumableId("product".to_owned()),
            play_purchase(),
            AppStore::default(),
            play_product_v1("other")
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn google_expiry_needs_an_ended_subscription_at_the_store() {
        for (state, expires_in_days, accepted) in [
            ("SUBSCRIPTION_STATE_ACTIVE", 30, false),
            ("SUBSCRIPTION_STATE_CANCELED", 30, false),
            ("SUBSCRIPTION_STATE_IN_GRACE_PERIOD", 3, false),
            ("SUBSCRIPTION_STATE_EXPIRED", -1, true),
            ("SUBSCRIPTION_STATE_ON_HOLD", 30, true),
            ("SUBSCRIPTION_STATE_PAUSED", 30, true),
        ] {
            for notification in [
                play_subscription_notification(EXPIRED),
                play_voided_notification(SUBSCRIPTION),
            ] {
                let result = google(notification, play_subscription(state, expires_in_days)).await;
                assert_eq!(result.is_ok(), accepted, "{state}");
            }
        }
    }

    #[tokio::test]
    async fn google_renewal_needs_an_entitled_subscription_at_the_store() {
        for (state, expires_in_days, accepted) in [
            ("SUBSCRIPTION_STATE_ACTIVE", 30, true),
            ("SUBSCRIPTION_STATE_IN_GRACE_PERIOD", 3, true),
            ("SUBSCRIPTION_STATE_EXPIRED", -1, false),
            ("SUBSCRIPTION_STATE_ON_HOLD", 30, false),
        ] {
            let result = google(
                play_subscription_notification(RENEWED),
                play_subscription(state, expires_in_days),
            )
            .await;
            assert_eq!(result.is_ok(), accepted, "{state}");
        }
    }

    #[tokio::test]
    async fn google_one_time_void_needs_a_cancelled_or_refunded_purchase_at_the_store() {
        for (state, offer, accepted) in [
            (
                "PURCHASED",
                json!({ "quantity": 1, "refundableQuantity": 1 }),
                false,
            ),
            ("PURCHASED", json!({}), false),
            ("PENDING", json!({}), false),
            ("CANCELLED", json!({}), true),
            (
                "PURCHASED",
                json!({ "quantity": 3, "refundableQuantity": 2 }),
                true,
            ),
            ("PURCHASED", json!({ "refundableQuantity": 0 }), true),
        ] {
            let result = google(
                play_voided_notification(ONE_TIME),
                play_product(state, offer.clone()),
            )
            .await;
            assert_eq!(result.is_ok(), accepted, "{state} {offer}");
        }
    }

    // Stores left out.
    // ------------------------------------------------------------------------

    fn assert_not_configured<T: std::fmt::Debug>(result: Result<T, ServerError>, operation: &str) {
        let error = result.unwrap_err();
        assert!(
            error.to_string().contains(&format!("'{operation}' needs")),
            "unexpected error: {error}"
        );
    }

    #[tokio::test]
    async fn app_store_calls_fail_without_the_app_store() {
        let repository = FakeRepository {
            app_store: None,
            google_play: google_play(play_product_v1("product"), json!({})),
        };
        assert_not_configured(
            repository
                .verify_and_get_details(
                    IapNonConsumableId("product".to_owned()),
                    apple_purchase(),
                    false,
                )
                .await,
            "verify_and_get_details",
        );
        assert_not_configured(
            repository.parse_apple_notification("").await,
            "parse_apple_notification",
        );
        assert_not_configured(
            repository.request_apple_test_notification(true).await,
            "request_apple_test_notification",
        );
        assert!(repository
            .verify_and_get_details(
                IapNonConsumableId("product".to_owned()),
                play_purchase(),
                false
            )
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn google_play_calls_fail_without_google_play() {
        let repository = FakeRepository {
            app_store: app_store(
                app_store_has(transaction("Non-Consumable", "1", json!({}))),
                apple_test_notification(),
            ),
            google_play: None,
        };
        assert_not_configured(
            repository
                .verify_and_get_details(
                    IapNonConsumableId("product".to_owned()),
                    play_purchase(),
                    false,
                )
                .await,
            "verify_and_get_details",
        );
        assert_not_configured(
            repository
                .consume(IapConsumableId("product".to_owned()), play_purchase())
                .await,
            "consume",
        );
        assert_not_configured(
            repository.parse_google_notification("", "").await,
            "parse_google_notification",
        );
        assert!(repository
            .verify_and_get_details(
                IapNonConsumableId("product".to_owned()),
                apple_purchase(),
                false
            )
            .await
            .is_ok());
    }
}
