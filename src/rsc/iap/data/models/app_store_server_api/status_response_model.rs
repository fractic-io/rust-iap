use serde::Deserialize;

use crate::internal::rsc::iap::data::models::app_store_server_notifications::response_body_v2_decoded_payload_model::SubscriptionStatus;

type JWSTransaction = String;
type JWSRenewalInfo = String;

/// Data structure returned by the App Store Server API when querying for the
/// statuses of a customer's auto-renewable subscriptions.
///
/// https://developer.apple.com/documentation/appstoreserverapi/statusresponse
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StatusResponseModel {
    /// An array of information for auto-renewable subscriptions, including
    /// App Store-signed transaction information and App Store-signed renewal
    /// information.
    pub(crate) data: Vec<SubscriptionGroupIdentifierItem>,
}

/// Information for auto-renewable subscriptions, including signed transaction
/// information and signed renewal information, for one subscription group.
///
/// https://developer.apple.com/documentation/appstoreserverapi/subscriptiongroupidentifieritem
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SubscriptionGroupIdentifierItem {
    /// An array of the most recent App Store-signed transaction information
    /// and App Store-signed renewal information for all auto-renewable
    /// subscriptions in the subscription group.
    pub(crate) last_transactions: Vec<LastTransactionsItem>,
}

/// The most recent App Store-signed transaction information and App
/// Store-signed renewal information for an auto-renewable subscription.
///
/// https://developer.apple.com/documentation/appstoreserverapi/lasttransactionsitem
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LastTransactionsItem {
    /// The original transaction identifier of the auto-renewable
    /// subscription.
    pub(crate) original_transaction_id: String,
    /// The status of the auto-renewable subscription.
    pub(crate) status: SubscriptionStatus,
    /// Transaction information signed by the App Store, in JSON Web Signature
    /// (JWS) format.
    pub(crate) signed_transaction_info: JWSTransaction,
    /// Subscription renewal information signed by the App Store, in JSON Web
    /// Signature (JWS) format.
    pub(crate) signed_renewal_info: Option<JWSRenewalInfo>,
}
