# Domain knowledge

## Apple vs Google vocabulary

- Apple `transactionId` ≈ Google `purchaseToken`.
- Apple `productId` / `bundleId` ≈ Google `sku`.
- Apple sends server notifications as JWS; Google uses JWT plus an RTDN
  header signature.

## Purchase state model

- *Active* means the entitlement should be granted.
- A subscription in its grace period counts as *inactive*.
- Apple marks consumables as consumed immediately; Google requires an
  explicit `consume` call.

## Sandbox vs production

- Apple sets `is_sandbox` inside the JWS payload.
- Google sandbox is inferred from the package name suffix (`.debug`, `.dev`).

## Prices

- Prices are micro-units (1 000 000 µ = 1 unit), handled as `i64`.
- Currency codes are ISO-4217, but some codes are partner-specific: validate.

## Security

- A server notification is a hint that a purchase changed, not the record of
  the change. Its signature is checked, but what `parse_*_notification`
  returns is built from the store's API answer for that purchase, so that a
  forged or replayed notification cannot revoke or extend an entitlement:
  - Apple refund / revoke: the transaction (Get Transaction Info) must carry
    a revocation date.
  - Apple subscription events: the status from Get All Subscription Statuses
    must fit the event (expired, billing retry or revoked for an end; active
    or grace period for a renewal), and expiry comes from the latest
    transaction there, not from the notification.
  - Google subscription events and voided subscriptions:
    `purchases.subscriptionsv2` must show the subscription entitled for a
    renewal, and paused, on hold or fully expired for an end.
  - Google voided one-time purchase: `purchases.productsv2` (which needs only
    the token) must show it cancelled, or refunded in part.

  A notification the store does not bear out fails with
  `NotificationNotConfirmedByStore`. A genuine one that arrives before the
  store's record changed fails the same way and passes when the store sends
  it again.

- Google RTDN is validated against the global JWK set (`GOOGLE_JWK_URL`),
  which rotates every few hours.
- Apple's JWS verification needs an OAuth 2.0 bearer token with scope
  `appstoreconnect-v1`.
- All network operations time out after 5 s; the caller decides on retries.
