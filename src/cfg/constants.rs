pub(crate) const GOOGLE_JWK_URL: &str = "https://www.googleapis.com/oauth2/v3/certs";

// Google workload identity federation.
pub(crate) const GOOGLE_STS_TOKEN_URL: &str = "https://sts.googleapis.com/v1/token";
pub(crate) const GOOGLE_IAM_CREDENTIALS_URL: &str = "https://iamcredentials.googleapis.com/v1";
pub(crate) const GOOGLE_PLAY_DEVELOPER_API_SCOPE: &str =
    "https://www.googleapis.com/auth/androidpublisher";

// Extensions of the certificates that sign App Store receipts and notifications.
pub(crate) const APPLE_OID_RECEIPT_SIGNING_LEAF: &str = "1.2.840.113635.100.6.11.1";
pub(crate) const APPLE_OID_WWDR_INTERMEDIATE: &str = "1.2.840.113635.100.6.2.1";
