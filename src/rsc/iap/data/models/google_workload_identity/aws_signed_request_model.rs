use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde::Serialize;

/// The characters Google's own clients leave unescaped in a subject token.
const UNESCAPED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~')
    .remove(b'/');

/// A signed AWS STS `GetCallerIdentity` request. Google's Security Token
/// Service replays it against AWS to learn which AWS identity signed it.
///
/// https://cloud.google.com/iam/docs/workload-identity-federation-with-other-clouds#rest
#[derive(Debug, Serialize)]
pub struct AwsSignedRequestModel {
    pub(crate) url: String,
    pub(crate) method: String,
    pub(crate) headers: Vec<AwsSignedRequestHeader>,
}

#[derive(Debug, Serialize)]
pub struct AwsSignedRequestHeader {
    pub(crate) key: String,
    pub(crate) value: String,
}

impl AwsSignedRequestModel {
    /// The form the token exchange takes this request in: its JSON,
    /// URL-encoded.
    pub(crate) fn to_subject_token(&self) -> Result<String, serde_json::Error> {
        Ok(utf8_percent_encode(&serde_json::to_string(self)?, UNESCAPED).to_string())
    }
}
