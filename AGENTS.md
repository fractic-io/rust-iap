# fractic-iap

Stateless in-app-purchase verification for Apple (App Store Server API and
server notifications, JWS) and Google (Play Developer API, RTDN
notifications). `IapUtil` is the only entry point and returns domain
`IapDetails` / `IapUpdateNotification`; vendor structs never leave the
crate. `IapConfig` (`cfg/config.rs`) holds one optional config per store, and a
call that needs a store left out fails with `StoreNotConfigured`. Each store
has a context view (`cfg/context.rs`) that its config is built from. Google
tokens come from workload identity federation with the process's AWS identity
(`google_workload_identity_datasource`), never from a key; both stores' API
tokens are cached and renewed by `TokenCache` (`rsc/iap/data/+.rs`).

- `src/hdr/mod.rs` is the public interface: it lists every name a client can
  import, and `lib.rs` re-exports it at the crate root. Code can move behind
  it freely; a name added, renamed or removed there changes the interface.
- `README.md` is also the crate's rustdoc front page, and its examples run
  as doctests.
- A new platform is a datasource module implementing the HTTP contract,
  `StorePurchase` for its purchase models, domain entities if new concepts
  arise, and a thin adapter in `IapRepositoryImpl`; `IapUtil` stays stable.
- Security-sensitive. `data/processors/apple_jws.rs` checks Apple's JWS
  chains against the one certificate in `res/trust/` (Apple Root CA G3), and
  Google's notifications are checked against the Google JWK set. Never log
  tokens or receipts, and never write secrets to disk. The crate keeps no
  record of purchases: storing them is up to the caller.

## Docs

- `_/domain_knowledge.md`: Apple vs Google vocabulary, purchase states,
  sandbox detection, prices, security notes.
