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
- `SubscriptionDetails::paid_period_id` is what tells one paid period from
  the next: Apple's latest transaction id, Google's
  `latestSuccessfulOrderId`. Google's `latestOrderId` also names an order
  that is still unpaid in a grace period, so it counts only while the
  subscription is active or cancelled.
- Access lasts through a billing grace period (`expiration_time` is then the
  end of that period) and through the rest of a cancelled period. It ends in
  Apple's billing retry and Google's on-hold and paused states.
- The refund of one period does not end a subscription that has renewed
  since: it is reported as `SubscriptionExpiryChanged`, not as an end.

## Sandbox vs production

- Apple sets `is_sandbox` inside the JWS payload.
- Google marks a test purchase in the API answer (`purchaseType`,
  `testPurchase`).
- `verify_and_get_details` accepts purchases made in a store's test mode
  instead of rejecting them, because Apple's App Review team buys in test mode
  against the production backend. It marks them with `is_sandbox` so that the
  caller can decide what they unlock. Only testers the developer sets up, and
  App Review, can make them.

## What the stores answer for a purchase they refuse

- The App Store answers 404 from the production endpoint for a sandbox
  purchase, so only a 404 from both endpoints means that it has none.
- Google Play answers a purchase token it never issued with 400 and the
  reason `invalid`, a token of another product with 400
  `purchaseTokenDoesNotMatchProductId`, and a one-time purchase's token read
  as a subscription with 404 `notFound`. A wrong package name is a 404 too
  (`applicationNotFound`), which is a broken configuration and not a refusal.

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
