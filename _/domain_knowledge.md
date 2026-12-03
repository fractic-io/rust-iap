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

## Sandbox vs production

- Apple sets `is_sandbox` inside the JWS payload.
- Google marks a test purchase in the API answer (`purchaseType`,
  `testPurchase`).
- Only accounts the developer lets in make test purchases: App Store sandbox
  accounts, TestFlight testers, App Review, Google Play license testers. App
  Review buys in the sandbox against the production server, so a test purchase
  is not rejected here: `verify_and_get_details` reports it with
  `is_sandbox`, and the caller decides what it grants.

## Prices

- Prices are micro-units (1 000 000 µ = 1 unit), handled as `i64`.
- Currency codes are ISO-4217, but some codes are partner-specific: validate.

## Security

- A purchase id names a purchase, not what it bought: the App Store and
  Google Play's subscription API find a purchase by its id alone.
  `verify_and_get_details` therefore checks that the purchase is of the
  requested product (and, for Apple, of this app's bundle) and fails with
  `PurchaseOfAnotherProduct` otherwise. A Google subscription is read through
  its line items of that product only.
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
