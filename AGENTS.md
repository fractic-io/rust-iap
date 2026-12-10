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
tokens are cached and renewed by `TokenCache` (`rsc/iap/data/+.rs`).

- A new platform is a datasource module implementing the HTTP contract,
  extensions to `TypedProductId` and the domain entities if new concepts
  arise, and a thin adapter in `IapRepositoryImpl`; `IapUtil` stays stable.
- Security-sensitive: verify signatures with the embedded trust root
  (`res/trust/`, Apple Root CA G3, checked in `data/processors/apple_jws.rs`)
  and the Google JWK set; never log tokens or receipts; secrets are never
  written to disk. Purchase history is the caller's business, not this
  crate's.

## Docs

- `_/domain_knowledge.md`: Apple vs Google vocabulary, purchase states,
  sandbox detection, prices, security notes.
