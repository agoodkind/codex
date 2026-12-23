//! Tracks client runtime changes and turn starts admitted before a shutdown drain.
//! Reopening a temporary workspace pause wakes pending work to retry admission.

use codex_app_server_protocol::JSONRPCErrorError;
use codex_extension_api::TurnStartAdmission;
use codex_protocol::ThreadId;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use tokio::sync::watch;

use crate::error_code::invalid_request;
use crate::error_code::server_draining_error;

// [ag] See fork.rs.
mod fork;
pub(crate) use fork::ChatRequest;
use fork::Pause;
use fork::updating_error;

#[derive(Debug, Default)]
struct AdmissionState {
    closed: bool,
    pause: Option<Pause>,
    active: usize,
    local: HashMap<ThreadId, LocalRequests>,
}

#[derive(Debug, Default)]
struct LocalRequests {
    active: usize,
    starts: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct TurnAdmission {
    state: Arc<Mutex<AdmissionState>>,
    active_tx: watch::Sender<usize>,
    resumed_tx: watch::Sender<()>,
}

impl Default for TurnAdmission {
    fn default() -> Self {
        Self {
            state: Arc::new(Mutex::new(AdmissionState::default())),
            active_tx: watch::channel(0).0,
            resumed_tx: watch::channel(()).0,
        }
    }
}

pub(crate) struct TurnPermit(TurnAdmission, Option<(ThreadId, ChatRequest)>);
pub(crate) struct TurnAdmissionPause(TurnAdmission);

impl TurnAdmission {
    pub(crate) fn rolling(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pause
            == Some(Pause::Rolling)
    }

    pub(crate) async fn pause(&self) -> Result<TurnAdmissionPause, JSONRPCErrorError> {
        let mut active = self.subscribe_active();
        let pause = self
            .try_pause(Pause::Workspace)
            .ok_or_else(|| invalid_request("Runtime changes are already paused"))?;
        tokio::time::timeout(
            std::time::Duration::from_secs(/*secs*/ 10),
            active.wait_for(|active| *active == 0),
        )
        .await
        .map_err(|_| invalid_request("Work is still starting; retry the workspace switch"))?
        .map_err(|_| invalid_request("Turn admission is unavailable"))?;
        Ok(pause)
    }

    pub(crate) fn begin_drain(&self) {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .closed = true;
    }

    pub(crate) fn subscribe_active(&self) -> watch::Receiver<usize> {
        self.active_tx.subscribe()
    }

    // Admit and close take the same short lock. The permit keeps shutdown from
    // finishing while an earlier request is still preparing or submitting work.
    pub(crate) fn admit(&self) -> Result<TurnPermit, JSONRPCErrorError> {
        self.admit_request(false, None)
    }

    fn admit_request(
        &self,
        allow_during_update: bool,
        local: Option<(ThreadId, ChatRequest)>,
    ) -> Result<TurnPermit, JSONRPCErrorError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed || state.pause == Some(Pause::Restarting) {
            return Err(server_draining_error());
        }
        let tracked = match (&state.pause, local) {
            (Some(Pause::Rolling), Some((id, kind))) => {
                let requests = state.local.get_mut(&id).ok_or_else(updating_error)?;
                if kind == ChatRequest::CoreStart && requests.starts == 0 {
                    return Err(updating_error());
                }
                requests.active += 1;
                requests.starts += usize::from(kind == ChatRequest::Start);
                local
            }
            (Some(Pause::Updating | Pause::Rolling), _) if !allow_during_update => {
                return Err(updating_error());
            }
            _ => None,
        };
        if state.pause == Some(Pause::Workspace) {
            return Err(invalid_request(
                "Workspace change in progress; retry when it completes",
            ));
        }
        state.active += 1;
        self.active_tx.send_replace(state.active);
        Ok(TurnPermit(self.clone(), tracked))
    }
}

impl Drop for TurnAdmissionPause {
    fn drop(&mut self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // [ag] Rollback can overlap queued requests. Keep their permits valid
        // until they finish, even if another update starts first.
        state.local.retain(|_, requests| requests.active != 0);
        state.pause = None;
        if !state.closed {
            self.0.resumed_tx.send_replace(());
        }
    }
}

impl TurnStartAdmission for TurnAdmission {
    fn admit_turn_start(&self) -> Option<Box<dyn Send>> {
        self.admit()
            .ok()
            .map(|permit| Box::new(permit) as Box<dyn Send>)
    }

    fn admit_user_turn_start(&self, id: ThreadId) -> Option<Box<dyn Send>> {
        self.admit_local(id, ChatRequest::CoreStart)
            .ok()
            .map(|permit| Box::new(permit) as Box<dyn Send>)
    }

    fn admission_updates(&self) -> Option<watch::Receiver<()>> {
        Some(self.resumed_tx.subscribe())
    }
}

impl Drop for TurnPermit {
    fn drop(&mut self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((id, kind)) = self.1
            && let Some(requests) = state.local.get_mut(&id)
        {
            requests.active -= 1;
            requests.starts -= usize::from(kind == ChatRequest::Start);
            if requests.active == 0 && state.pause != Some(Pause::Rolling) {
                state.local.remove(&id);
            }
        }
        state.active -= 1;
        self.0.active_tx.send_replace(state.active);
    }
}

#[cfg(test)]
#[path = "turn_admission_tests.rs"]
mod tests;
