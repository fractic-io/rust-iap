use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Request body of the IAM Service Account Credentials API's
/// `generateAccessToken`.
///
/// https://cloud.google.com/iam/docs/reference/credentials/rest/v1/projects.serviceAccounts/generateAccessToken
#[derive(Debug, Serialize)]
pub struct GenerateAccessTokenRequestModel<'a> {
    pub(crate) scope: [&'a str; 1],
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerateAccessTokenResponseModel {
    pub(crate) access_token: String,
    pub(crate) expire_time: DateTime<Utc>,
}
