# fractic-iap

Stateless helper for:

* Verifying Apple App Store & Google Play purchases (consumable, non-consumable, subscription).
* Parsing server-to-server update notifications (refunds, cancellations, expiry changes, …).

The crate is transport-agnostic and does not persist anything – bring your own database / message bus.

---

## Configuration

`IapUtil` is built from the settings of each store the app sells on. A store
left out is `None`, and a call that needs it fails with `StoreNotConfigured`.

```rust
use fractic_iap::{util::IapUtil, AppStoreConfig, GooglePlayConfig, IapConfig};

let iap = IapUtil::new(IapConfig {
    app_store: Some(AppStoreConfig {
        bundle_id: "com.example.app".into(),
        api_key: "<App Store Server API key, PEM>".into(),
        key_id: "<key id>".into(),
        issuer_id: "<issuer id>".into(),
    }),
    google_play: Some(GooglePlayConfig {
        package_name: "com.example.app".into(),
        workload_identity_audience: "<see Google credentials below>".into(),
        service_account: "<service account email>".into(),
        rtdn_audience: "<audience of the Pub/Sub push subscription>".into(),
    }),
})
.await?;
```

With [fractic-context](https://github.com/fractic-io/rust-context), each store
has a view whose values its config is built from, so that an app's context
declares only the stores it sells on:

```rust
use fractic_context::define_ctx;
use fractic_iap::{util::IapUtil, AppStoreConfig, GooglePlayConfig, IapConfig};

define_ctx! {
    name: Ctx,
    env {
        GOOGLE_WORKLOAD_IDENTITY_AUDIENCE: String,
        GOOGLE_SERVICE_ACCOUNT: String,
    },
    secrets_fetch_region: SECRETS_REGION,
    secrets_fetch_id: SECRETS_ID,
    secrets {
        APPLE_API_KEY: String,
        APPLE_KEY_ID: String,
        APPLE_ISSUER_ID: String,
    },
    deps {},
    views {
        fractic_iap::AppStoreCtxView,
        fractic_iap::GooglePlayCtxView,
    }
}

let ctx = Ctx::init().await?;
let iap = IapUtil::new(IapConfig {
    app_store: Some(AppStoreConfig::from_ctx(&*ctx, "com.example.app")),
    google_play: Some(GooglePlayConfig::from_ctx(
        &*ctx,
        "com.example.app",
        "<audience of the Pub/Sub push subscription>",
    )),
})
.await?;
```

## Use

```rust
use fractic_iap::entities::{IapDetails, IapNonConsumableId, IapPurchaseId, NonConsumableDetails};

let details: IapDetails<NonConsumableDetails> = iap
    .verify_and_get_details(
        IapNonConsumableId("product_sku".into()),
        IapPurchaseId::AppStoreTransactionId("tx_id".into()),
        /* include_price_info */ true,
    )
    .await?;
```

---

## Google credentials

The crate calls the Google Play Developer API as a service account, and holds
no key for it. It proves to Google which AWS identity the process runs as,
through [workload identity
federation](https://cloud.google.com/iam/docs/workload-identity-federation-with-other-clouds),
and receives a short-lived token of the service account. The AWS identity comes
from the default AWS credential chain, which in a Lambda function is its
execution role, and the AWS region must be set in the environment. On the
Google side this takes:

* A workload identity pool with an AWS provider for the AWS account. Its full
  resource name is the audience
  (`//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>`).
* An attribute mapping whose `google.subject` stays within Google's 127 bytes.
  The default maps the whole assumed-role ARN, which is longer than that for
  a typical Lambda role; `assertion.arn.extract('assumed-role/{role}/')` maps
  the role name alone.
* `roles/iam.workloadIdentityUser` on the service account for the pool's
  identities, the IAM Service Account Credentials API enabled, and the service
  account invited to the Play Console.

---

### Feature status

* ✅ Purchase verification for Apple / Google (all product types).
* ✅ Server-to-server notifications parsing (most events).
* ⬜ Subscription tier change events (Apple only).
* ⬜ Subscription price change events.