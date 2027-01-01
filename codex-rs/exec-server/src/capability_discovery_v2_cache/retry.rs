use super::*;

#[derive(Default)]
pub(super) struct RetryableLoad<T> {
    response: OnceCell<Arc<T>>,
    failure: Mutex<Option<RetryableLoadFailure>>,
}

struct RetryableLoadFailure {
    error: Arc<ExecServerError>,
    attempts: u32,
    next_retry_at: Instant,
}

impl<T> RetryableLoad<T> {
    pub(super) fn should_reuse(&self) -> bool {
        self.response.initialized() || self.cooldown_error().is_some()
    }

    fn cooldown_error(&self) -> Option<Arc<ExecServerError>> {
        self.failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .filter(|failure| Instant::now() < failure.next_retry_at)
            .map(|failure| Arc::clone(&failure.error))
    }

    pub(super) async fn get_or_try_init<F>(
        &self,
        discover: impl FnOnce() -> F,
    ) -> Result<Arc<T>, Arc<ExecServerError>>
    where
        F: Future<Output = Result<T, ExecServerError>>,
    {
        self.response
            .get_or_try_init(|| async {
                // Check here so waiting callers don't immediately retry a failed request.
                if let Some(error) = self.cooldown_error() {
                    return Err(error);
                }
                let result = discover().await;
                let mut failure_state = self
                    .failure
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match result {
                    Ok(response) => {
                        *failure_state = None;
                        Ok(Arc::new(response))
                    }
                    Err(error) => {
                        let attempts = failure_state
                            .as_ref()
                            .map_or(1, |failure| failure.attempts.saturating_add(1));
                        let delay = INITIAL_DISCOVERY_RETRY_DELAY
                            .saturating_mul(2_u32.saturating_pow(attempts - 1))
                            .min(MAX_DISCOVERY_RETRY_DELAY);
                        let error = Arc::new(error);
                        *failure_state = Some(RetryableLoadFailure {
                            error: Arc::clone(&error),
                            attempts,
                            next_retry_at: Instant::now() + delay,
                        });
                        Err(error)
                    }
                }
            })
            .await
            .cloned()
    }
}
