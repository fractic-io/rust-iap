#![allow(dead_code)]

use serde::Deserialize;

/// Data structure returned by the Google Play Developer API when querying for a
/// product purchase by its purchase token alone.
///
/// https://developers.google.com/android-publisher/api-ref/rest/v3/purchases.productsv2#ProductPurchaseV2
///
/// Whether fields are nullable is not documented explicitly in the API
/// reference, so reasonable assumptions are made.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProductPurchaseV2Model {
    /// Contains item-level info for a ProductPurchaseV2.
    #[serde(default)]
    pub(crate) product_line_item: Vec<ProductLineItem>,
    /// Information about the purchase state of the purchase.
    pub(crate) purchase_state_context: PurchaseStateContext,
    /// The order id associated with the purchase of the inapp product. May not
    /// be set if there is no order associated with the purchase.
    pub(crate) order_id: Option<String>,
}

/// Context about the purchase state.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PurchaseStateContext {
    /// The purchase state of the purchase.
    pub(crate) purchase_state: PurchaseState,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum PurchaseState {
    /// Purchase state unspecified. This value should never be set.
    #[serde(rename = "PURCHASE_STATE_UNSPECIFIED")]
    Unspecified,
    /// Purchased successfully.
    Purchased,
    /// Purchase canceled.
    Cancelled,
    /// The purchase is in a pending state and has not yet completed.
    Pending,

    #[serde(untagged)]
    Unknown(String),
}

/// Contains item-level info for a ProductPurchaseV2.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProductLineItem {
    /// The purchased product ID (for example, 'monthly001').
    pub(crate) product_id: String,
    /// The offer details for this item.
    pub(crate) product_offer_details: Option<ProductOfferDetails>,
}

/// Offer details information related to a purchase line item.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProductOfferDetails {
    /// The quantity associated with the purchase of the inapp product.
    pub(crate) quantity: Option<i32>,
    /// The quantity eligible for refund, i.e. quantity that hasn't been
    /// refunded. The value reflects quantity-based partial refunds and full
    /// refunds.
    pub(crate) refundable_quantity: Option<i32>,
}
