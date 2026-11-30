use serde::{Deserialize, Serialize};

/// Request body of the Security Token Service's token exchange.
///
/// https://cloud.google.com/iam/docs/reference/sts/rest/v1/TopLevel/token
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenExchangeRequestModel<'a> {
    pub(crate) grant_type: &'a str,
    /// The full resource name of the workload identity pool provider.
    pub(crate) audience: &'a str,
    pub(crate) scope: &'a str,
    pub(crate) requested_token_type: &'a str,
    pub(crate) subject_token: &'a str,
    pub(crate) subject_token_type: &'a str,
}

/// Response of the token exchange. The token stands for the federated AWS
/// identity; it is not yet a service account's.
#[derive(Debug, Deserialize)]
pub struct TokenExchangeResponseModel {
    pub(crate) access_token: String,
}
