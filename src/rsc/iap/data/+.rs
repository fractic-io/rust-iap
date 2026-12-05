use std::{
    future::Future,
    sync::{Mutex, PoisonError},
};

use chrono::{DateTime, TimeDelta, Utc};
use fractic_server_error::ServerError;

// Definitions.
// ----------------------------------------------------------------------------

/// A cached token is replaced once less than this is left of its lifetime, so
/// that a token handed out is still valid when the call that carries it
/// arrives.
pub(super) const MIN_REMAINING_LIFETIME: TimeDelta = TimeDelta::minutes(5);

#[derive(Clone)]
pub(super) struct ExpiringToken {
    pub(super) token: String,
    pub(super) expire_time: DateTime<Utc>,
}

/// The bearer token a datasource sends with its calls, kept until
/// `MIN_REMAINING_LIFETIME` before it expires.
#[derive(Default)]
pub(super) struct TokenCache(Mutex<Option<ExpiringToken>>);

// Public interface.
// ----------------------------------------------------------------------------

impl TokenCache {
    pub(super) fn holding(token: ExpiringToken) -> Self {
        Self(Mutex::new(Some(token)))
    }

    /// The cached token, or the one `renew` makes when the cached one is
    /// missing or about to expire.
    pub(super) async fn get_or_renew<F>(
        &self,
        renew: impl FnOnce() -> F,
    ) -> Result<String, ServerError>
    where
        F: Future<Output = Result<ExpiringToken, ServerError>>,
    {
        if let Some(cached) = self.fresh() {
            return Ok(cached.token);
        }
        let renewed = renew().await?;
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(renewed.clone());
        Ok(renewed.token)
    }

    fn fresh(&self) -> Option<ExpiringToken> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|cached| cached.expire_time - Utc::now() > MIN_REMAINING_LIFETIME)
    }
}
