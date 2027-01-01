//! [ag] Fork additions to `turn_admission`.

use super::*;

pub(crate) use codex_request_admission::turn::ChatRequest;
pub(crate) use codex_request_admission::turn::Pause;

pub(crate) fn updating_error() -> JSONRPCErrorError {
    let mut error = invalid_request("Update in progress, please wait.");
    error.data = Some(serde_json::json!({ "reason": "serverUpdating" }));
    error
}

impl AdmissionState {
    pub(super) fn track_request(
        &mut self,
        allow: bool,
        local: Option<(ThreadId, ChatRequest)>,
    ) -> Result<Option<(ThreadId, ChatRequest)>, JSONRPCErrorError> {
        use codex_request_admission::turn::Decision;
        let requests = local.and_then(|(id, _)| self.local.get_mut(&id));
        let action = codex_request_admission::turn::during_update(
            self.pause.as_ref(),
            allow,
            local.map(|(_, kind)| kind),
            requests.as_deref().map(LocalRequests::starts),
        );
        match action {
            Decision::Admit => Ok(None),
            Decision::Reject => Err(updating_error()),
            Decision::Track => {
                let requests = requests.ok_or_else(updating_error)?;
                requests.track(local.map(|(_, kind)| kind));
                Ok(local)
            }
        }
    }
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
        let idle = codex_request_admission::turn::should_check_idle(
            *admissions.borrow(),
            *running.borrow(),
        );
        if !idle || !check_idle.await {
            return None;
        }
        // A request can start and finish during the queue check. Retry even when
        // the admission count has already returned to zero.
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !codex_request_admission::turn::can_reserve_idle(
            state.closed,
            state.pause.as_ref(),
            || matches!(admissions.has_changed(), Ok(false)),
            || *running.borrow(),
        ) {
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
        if !codex_request_admission::turn::can_confirm_restart(state.active) {
            return false;
        }
        state.pause = Some(Pause::Restarting);
        true
    }
}
