# fractic-iap

Verifies App Store and Google Play purchases (consumable, non-consumable and
subscription) with the stores' APIs, and parses their server notifications
(refunds, cancellations, expiry changes) into one set of types. The crate
keeps no record of purchases: storing them is up to the caller.

## Use

```rust,no_run
# async fn example() -> Result<(), fractic_server_error::ServerError> {
use fractic_iap::{
    AppStoreConfig, GooglePlayConfig, IapConfig, IapDetails, IapNonConsumableId, IapPurchaseId,
    IapUtil, NonConsumableDetails,
};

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

let details: IapDetails<NonConsumableDetails> = iap
    .verify_and_get_details(
        IapNonConsumableId("product_sku".into()),
        IapPurchaseId::AppStoreTransactionId("tx_id".into()),
        /* include_price_info */ true,
    )
    .await?;
# Ok(())
# }
```

`IapUtil` is built from the settings of each store the application sells on.
A store left out is `None`, and a call that needs it fails with
`StoreNotConfigured`.

The type of the product id (`IapConsumableId`, `IapNonConsumableId`,
`IapSubscriptionId`) decides which details `verify_and_get_details` returns.
The call fails with `PurchaseNotFound`, `PurchaseOfAnotherProduct` or
`NotActive` when the store refuses the purchase, and with another error when
the store could not be asked. A purchase made in a store's test environment
is verified like any other and reported with `is_sandbox`.

### Notifications

```rust,no_run
# async fn example(
#     iap: &fractic_iap::IapUtil,
#     authorization_header: &str,
#     body: &str,
# ) -> Result<(), fractic_server_error::ServerError> {
use fractic_iap::NotificationDetails;

let notification = iap.parse_google_notification(authorization_header, body).await?;
if let NotificationDetails::SubscriptionEnded { purchase_id, .. } = notification.details {
    // Withdraw what the subscription `purchase_id` unlocked.
}
# Ok(())
# }
```

`parse_apple_notification` takes the body of an App Store Server Notification
(version 2). `parse_google_notification` takes the `Authorization` header and
the body of the Pub/Sub push request that delivers a real-time developer
notification.

Both check the signature and then read the purchase from the store's API, so
what a notification reports is the store's own record. When that record does
not show the reported change, the call fails with
`NotificationNotConfirmedByStore`. A genuine notification can arrive before
the store's record has changed, and the store sends it again only when the
caller answers the request with an error.

A change that affects neither whether a purchase is valid nor when it
expires, such as a price change, is reported as `NotificationDetails::Other`.

### Configuration from a context

With [fractic-context](https://github.com/fractic-io/rust-context), each store
has a view whose values its config is built from, so that an application's
context declares only the stores it sells on:

```rust,no_run
use fractic_context::define_ctx;
use fractic_iap::{AppStoreConfig, GooglePlayConfig, IapConfig, IapUtil};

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

# async fn example() -> Result<(), fractic_server_error::ServerError> {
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
# Ok(())
# }
# fn main() {}
```

### Google credentials

The crate calls the Google Play Developer API as a service account, and holds
no key for it. It proves to Google which AWS identity the process runs as,
through [workload identity
federation](https://cloud.google.com/iam/docs/workload-identity-federation-with-other-clouds),
and receives a short-lived token of the service account. The AWS identity comes
from the default AWS credential chain, which in a Lambda function is its
execution role, and the AWS region must be set in the environment. On the
Google side this takes:

- A workload identity pool with an AWS provider for the AWS account. Its full
  resource name is the audience
  (`//iam.googleapis.com/projects/<number>/locations/global/workloadIdentityPools/<pool>/providers/<provider>`).
- An attribute mapping whose `google.subject` stays within Google's 127 bytes.
  The default maps the whole assumed-role ARN, which is longer than that for
  a typical Lambda role; `assertion.arn.extract('assumed-role/{role}/')` maps
  the role name alone.
- `roles/iam.workloadIdentityUser` on the service account for the pool's
  identities, the IAM Service Account Credentials API enabled, and the service
  account invited to the Play Console.

## Status

Beta. The interface is the crate root: every public name is imported as
`fractic_iap::<Name>`. It can still change between versions.
