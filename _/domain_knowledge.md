# Domain knowledge

## Apple vs Google vocabulary

- Apple `transactionId` ≈ Google `purchaseToken`.
- Apple `productId` / `bundleId` ≈ Google `sku`.
- Apple sends server notifications as JWS; Google uses JWT plus an RTDN
  header signature.

## Purchase state model

- *Active* means the entitlement should be granted.
- Apple marks consumables as consumed immediately; Google requires an
  explicit `consume` call.

## Subscriptions

- The App Store keeps one purchase (the original transaction id) through
  renewals, upgrades, downgrades and a new subscription after the old one
  lapsed; every paid period is a transaction of its own. An earlier
  transaction stays unrevoked and unexpired-looking after an upgrade, so a
  subscription is read through its status (`GetAllSubscriptionStatuses`),
  never through the transaction the caller holds.
- Google Play keeps the purchase token through renewals, but issues a new one
  for an upgrade, a downgrade or a re-signup before the subscription lapsed.
  The new purchase names the old token (`linkedPurchaseToken`, reported as
  `SubscriptionDetails::replaced_purchase_id`), and the old token then
  unlocks nothing. A new subscription after a lapse has no such link.
- Google's `latestOrderId` names the latest order whether or not it was paid,
  such as the unpaid one of a grace period, and the API reference no longer
  lists it. `lineItems[].latestSuccessfulOrderId` names the last paid one.
- Access lasts through a billing grace period and through the rest of a
  cancelled period. It ends in Apple's billing retry and in Google's on-hold
  and paused states.

## Prices

- Prices are micro-units (1 000 000 µ = 1 unit), handled as `i64`.
- Currency codes are ISO-4217, but some codes are partner-specific: validate.

## Security

- A purchase id says nothing about what was bought: the App Store and Google
  Play's subscription API find a purchase by its id alone. So
  `verify_and_get_details` compares the product (and Apple's bundle id) with
  the request itself, and reads a Google subscription through the line items
  of the requested product only.
- A server notification is a hint that a purchase changed, not the record of
  the change. `parse_*_notification` checks its signature, then reads the
  purchase from the store's API and reports what the store shows, so that a
  forged or replayed notification cannot revoke or extend an entitlement. One
  the store does not bear out fails with `NotificationNotConfirmedByStore`. A
  genuine notification can arrive before the store's record has changed: it
  fails the same way, and passes when the store sends it again, which the
  store does only if the caller answered with an error.
- Google RTDN is validated against the global JWK set (`GOOGLE_JWK_URL`),
  which rotates every few hours.
