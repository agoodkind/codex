//! Share retry deadlines across terminal launches without keeping a background task alive.

use super::AccountRequestProcessor;
use super::internal_error;
use super::workspace_routing::AccountRead;
use super::workspace_routing::AccountReadError;
use super::workspace_routing::WorkspaceRoutingError;
use super::workspace_routing::WorkspaceRoutingKey;
use codex_app_server_protocol::JSONRPCErrorError;
use codex_backend_client::AccountsCheckResponse;
use codex_backend_client::RequestError;
use codex_http_client::HttpError;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::sync::Semaphore;
use tokio::sync::SemaphorePermit;
use tokio::time::Instant;

mod retry; // [ag]
use retry::Retry;
use retry::temporary_connection_failure;

// A later arrival can start discovery first while an earlier terminal loads config.
// Only the terminal that makes the request advances the shared delay.
pub(super) async fn acquire_discovery(
    discovery: &Semaphore,
    deadline: Instant,
    share_retry: bool,
) -> Result<SemaphorePermit<'_>, WorkspaceRoutingError> {
    let permit = discovery.acquire();
    let result = if share_retry {
        tokio::time::timeout_at(deadline, permit)
            .await
            .map_err(|_| WorkspaceRoutingError::NetworkUnavailable(1000))?
    } else {
        permit.await
    };
    result.map_err(|_| WorkspaceRoutingError::DiscoveryCancelled)
}

#[derive(Clone, Default)]
pub(super) struct WorkspaceRetries(Arc<Mutex<HashMap<WorkspaceRoutingKey, Retry>>>);

impl WorkspaceRetries {
    // Preserve backend errors for the existing authentication recovery path.
    pub(super) async fn check(
        &self,
        key: &WorkspaceRoutingKey,
        deadline: Instant,
        request: impl Future<Output = Result<AccountsCheckResponse, RequestError>>,
    ) -> Result<Result<AccountsCheckResponse, RequestError>, WorkspaceRoutingError> {
        self.check_deadline(key).await?;
        let result = tokio::time::timeout_at(deadline, request)
            .await
            .unwrap_or_else(|_| Err(HttpError::Timeout.into()));
        self.record(key, result.as_ref().err()).await?;
        Ok(result)
    }

    // The caller owns the discovery permit until it records the outcome.
    async fn check_deadline(&self, key: &WorkspaceRoutingKey) -> Result<(), WorkspaceRoutingError> {
        let mut retries = self.0.lock().await;
        let now = Instant::now();
        // A disconnected terminal stops requesting retries. Forget abandoned schedules.
        retries.retain(|_, retry| retry.retain(now));
        if let Some(remaining) = retries.get(key).and_then(|retry| retry.remaining(now)) {
            return Err(WorkspaceRoutingError::NetworkUnavailable(remaining));
        }
        Ok(())
    }

    async fn record(
        &self,
        key: &WorkspaceRoutingKey,
        error: Option<&RequestError>,
    ) -> Result<(), WorkspaceRoutingError> {
        let mut retries = self.0.lock().await;
        let previous = retries.remove(key);
        if !error.is_some_and(temporary_connection_failure) {
            return Ok(());
        }
        let retry = Retry::next(previous, Instant::now());
        let delay = retry.delay_ms();
        retries.insert(key.clone(), retry);
        Err(WorkspaceRoutingError::NetworkUnavailable(delay))
    }
}

pub(super) fn retry_response(delay: u64) -> JSONRPCErrorError {
    let mut error = internal_error(WorkspaceRoutingError::NetworkUnavailable(delay).to_string());
    error.data = Some(serde_json::json!({
        "reason": "workspaceNetworkUnavailable",
        "retryAfterMs": delay,
    }));
    error
}

impl AccountRequestProcessor {
    pub(super) async fn read_client_account(
        &self,
        startup: Option<&Mutex<Option<u64>>>,
    ) -> Result<AccountRead, AccountReadError> {
        let Some(startup) = startup else {
            return self.read_account(None).await;
        };
        let mut pending_owner = startup.lock().await;
        let changes = self.auth_manager.auth_change_state_receiver();
        let owner = changes.borrow().owner_generation;
        if pending_owner
            .take()
            .is_some_and(|previous| previous != owner)
        {
            return Err(WorkspaceRoutingError::AccountChanged.into());
        }
        let result = self.read_account_with_network_retry(None, true).await;
        if changes.borrow().owner_generation != owner {
            return Err(WorkspaceRoutingError::AccountChanged.into());
        }
        if matches!(
            result,
            Err(AccountReadError::Routing(
                WorkspaceRoutingError::NetworkUnavailable(_)
            ))
        ) {
            *pending_owner = Some(owner);
        }
        result
    }
}
