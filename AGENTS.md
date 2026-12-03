# fractic-iap

Stateless in-app-purchase verification for Apple (App Store Server API and
server notifications, JWS) and Google (Play Developer API, RTDN
notifications). `IapUtil` is the only public touchpoint and returns domain
`IapDetails` / `IapUpdateNotification`; vendor structs never leave the
crate. `IapCtxView` carries the Apple credentials and names the Google service
account, whose tokens come from workload identity federation with the
process's AWS identity (`google_workload_identity_datasource`), never from a
key. Layout: `src/_.rs` is the module map; `cfg/` holds the context view and
constants; `rsc/iap` is the one resource, with `domain/{entities,repositories}`
(the `IapRepository` trait and its errors) and
`data/{datasources,models/<vendor api>,processors,repositories_impl}`; `hdr/`
is the public surface that `lib.rs` re-exports, `IapUtil` (`hdr/util.rs`)
included. `res/trust/` holds the one certificate Apple's JWS chains are
trusted under, Apple Root CA G3, which `data/processors/apple_jws.rs` checks
against.

Flow: `IapUtil::from_context` / `from_values` (`for_google_play` for an app
without App Store credentials) builds an `IapRepositoryImpl` wiring the Apple
and Google datasources; `verify_and_get_details` → `IapRepository` → datasource
(`app_store_server_api` / `google_play_developer_api`) → raw JSON / JWS models →
`IapDetails<T>`; `parse_*_notification` validates the signature (Google JWK set,
Apple JWS), then reads the purchase from the store's API and builds the
`IapUpdateNotification` from that answer (`_/domain_knowledge.md`, "Security");
`consume` delegates to Google Play, a no-op for Apple by contract.

- Keep `cargo clippy --all-targets --all-features -- -D warnings` clean.
- A new platform is a datasource module implementing the HTTP contract,
  extensions to `TypedProductId` and the domain entities if new concepts
  arise, and a thin adapter in `IapRepositoryImpl`; `IapUtil` stays stable.
- Security-sensitive: verify signatures with the embedded trust root and
  the Google JWK set; never log tokens or receipts; secrets are never
  written to disk. Purchase history is the caller's business, not this
  crate's.

## Docs

- `_/domain_knowledge.md`: Apple vs Google vocabulary, purchase states,
  sandbox detection, prices, security notes.
