//! [ag] Fork additions to `turn_admission`.

use super::*;

// [ag] During an update, clients can still attach and answer a running turn.
#[derive(Debug, PartialEq)]
pub(crate) enum Pause {
    Workspace,
    Rolling,
    Updating,
    Restarting,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ChatRequest {
    Start,
    Continue,
    CoreStart,
}

pub(crate) fn updating_error() -> JSONRPCErrorError {
    let mut error = invalid_request("Update in progress, please wait.");
    error.data = Some(serde_json::json!({ "reason": "serverUpdating" }));
    error
}

impl TurnAdmission {
    pub(crate) fn try_pause(&self, reason: Pause) -> Option<TurnAdmissionPause> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed || state.pause.is_some() {
            return None;
        }
        state.pause = Some(reason);
        Some(TurnAdmissionPause(self.clone()))
    }

    // [ag] Only the successor may start queued prompts during a handoff.
    pub(crate) fn pause_for_handoff(&self) -> Option<TurnAdmissionPause> {
        self.try_pause(Pause::Rolling)
    }

    // The existing handoff pause reopens admission if the updater disconnects.
    pub(crate) fn reserve_retirement(&self) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed || state.active != 0 || state.pause != Some(Pause::Rolling) {
            return false;
        }
        state.pause = Some(Pause::Restarting);
        true
    }

    // [ag] Reserve a chat only after its last request completes Core submission.
    pub(crate) fn allow_local(&self, ids: impl IntoIterator<Item = ThreadId>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for id in ids {
            state.local.entry(id).or_default();
        }
    }

    pub(crate) fn reserve_chats(&self, ids: &[ThreadId]) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed
            || state.pause != Some(Pause::Rolling)
            || ids.is_empty()
            || ids.iter().any(|id| {
                state
                    .local
                    .get(id)
                    .is_none_or(|requests| requests.active != 0)
            })
        {
            return false;
        }
        for id in ids {
            state.local.remove(id);
        }
        true
    }

    // [ag] The router checks ownership under its lock. Include chats that
    // opened before the initial inventory or after its most recent refresh.
    pub(crate) fn admit_routed(&self, id: ThreadId, kind: ChatRequest) -> Option<TurnPermit> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed || state.pause != Some(Pause::Rolling) {
            return None;
        }
        let requests = state.local.entry(id).or_default();
        requests.active += 1;
        requests.starts += usize::from(kind == ChatRequest::Start);
        state.active += 1;
        self.active_tx.send_replace(state.active);
        Some(TurnPermit(self.clone(), Some((id, kind))))
    }

    pub(crate) fn admit_local(
        &self,
        id: ThreadId,
        kind: ChatRequest,
    ) -> Result<TurnPermit, JSONRPCErrorError> {
        self.admit_request(kind == ChatRequest::Continue, Some((id, kind)))
    }

    pub(crate) fn pause_for_update(&self) -> Option<TurnAdmissionPause> {
        self.try_pause(Pause::Updating)
    }

    // [ag] Pause new turns only if the server stays idle during the update check.
    pub(crate) async fn pause_if_idle(
        &self,
        running: &watch::Receiver<usize>,
        check_idle: impl std::future::Future<Output = bool>,
    ) -> Option<TurnAdmissionPause> {
        let admissions = self.subscribe_active();
        if *admissions.borrow() != 0 || *running.borrow() != 0 || !check_idle.await {
            return None;
        }
        // A request can start and finish during the queue check. Retry even when
        // the admission count has already returned to zero.
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.closed
            || state.pause.is_some()
            || !matches!(admissions.has_changed(), Ok(false))
            || *running.borrow() != 0
        {
            return None;
        }
        state.pause = Some(Pause::Restarting);
        Some(TurnAdmissionPause(self.clone()))
    }

    pub(crate) fn admit_during_update(&self) -> Result<TurnPermit, JSONRPCErrorError> {
        self.admit_request(true, None)
    }
}

impl TurnAdmissionPause {
    // [ag] Exclude late attachments before confirming the restart with the updater.
    pub(crate) fn reserve_restart(&self) -> bool {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.active != 0 {
            return false;
        }
        state.pause = Some(Pause::Restarting);
        true
    }
}
