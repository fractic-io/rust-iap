# fractic-iap

Stateless in-app-purchase verification for Apple (App Store Server API and
server notifications, JWS) and Google (Play Developer API, RTDN
notifications). `IapUtil` is the only public touchpoint and returns domain
`IapDetails` / `IapUpdateNotification`; vendor structs never leave the
crate. `IapConfig` (`cfg/config.rs`) holds one optional config per store, and a
call that needs a store left out fails with `StoreNotConfigured`. Each store
has a context view (`cfg/context.rs`) that its config is built from. Google
tokens come from workload identity federation with the process's AWS identity
(`google_workload_identity_datasource`), never from a key; both stores' API
tokens are cached and renewed by `TokenCache` (`rsc/iap/data/+.rs`). Layout:
`src/_.rs` is the module map; `cfg/` holds the configs, the context views and
constants; `rsc/iap` is the one resource, with `domain/{entities,repositories}`
(the `IapRepository` trait and its errors) and
`data/{datasources,models/<vendor api>,processors,repositories_impl}`; `hdr/`
is the public surface that `lib.rs` re-exports, `IapUtil` (`hdr/util.rs`)
included. `res/trust/` holds the one certificate Apple's JWS chains are
trusted under, Apple Root CA G3, which `data/processors/apple_jws.rs` checks
against.

Flow: `IapUtil::new` builds an `IapRepositoryImpl` wiring the datasources of
the configured stores; `verify_and_get_details` → `IapRepository` → datasource
(`app_store_server_api` / `google_play_developer_api`) → raw JSON / JWS models →
`IapDetails<T>`; `parse_*_notification` validates the signature (Google JWK set,
Apple JWS), then reads the purchase from the store's API and builds the
`IapUpdateNotification` from that answer (`_/domain_knowledge.md`, "Security");
`consume` delegates to Google Play, a no-op for Apple by contract.

- Keep `cargo clippy --all-targets --all-features -- -D warnings` clean.
- A new platform is a datasource module implementing the HTTP contract,
  `StorePurchase` for its purchase models, domain entities if new concepts
  arise, and a thin adapter in `IapRepositoryImpl`; `IapUtil` stays stable.
- Security-sensitive: verify signatures with the embedded trust root and
  the Google JWK set; never log tokens or receipts; secrets are never
  written to disk. Purchase history is the caller's business, not this
  crate's.

## Docs

- `_/domain_knowledge.md`: Apple vs Google vocabulary, purchase states,
  sandbox detection, prices, security notes.
