//! [ag] Apply the admission policy to the live daemon before and after serialization.

use super::ConnectionSessionState;
use super::MessageProcessor;
use crate::error_code::invalid_request;
use crate::turn_admission::ChatRequest;
use crate::turn_admission::TurnPermit;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ClientRequestSerializationScope;
use codex_app_server_protocol::JSONRPCErrorError;
use codex_protocol::ThreadId;
use codex_request_admission::Gate;
use codex_request_admission::Request;

#[cfg(test)]
mod tests;

fn operation(request: &ClientRequest) -> Request<'_> {
    match request {
        ClientRequest::ThreadStart { .. } => Request::NewChat,
        ClientRequest::ThreadResume { params, .. } => Request::Resume(&params.thread_id),
        ClientRequest::ThreadUnsubscribe { params, .. } => Request::Detach(&params.thread_id),
        ClientRequest::ThreadQueueAdd { params, .. } => Request::Queue(&params.thread_id),
        ClientRequest::TurnModeSwitch { .. } | ClientRequest::TurnModelSwitch { .. } => {
            Request::ChangeSettings
        }
        ClientRequest::TurnSteer { params, .. } => Request::Steer(&params.thread_id),
        ClientRequest::TurnStart { params, .. } => Request::StartTurn(&params.thread_id),
        ClientRequest::ThreadFork { .. }
        | ClientRequest::ThreadRevert { .. }
        | ClientRequest::ThreadSettingsUpdate { .. }
        | ClientRequest::ThreadEnvironmentAttach { .. }
        | ClientRequest::TurnSettingsUpdate { .. }
        | ClientRequest::ThreadDelete { .. }
        | ClientRequest::ThreadArchive { .. } => Request::Write,
        ClientRequest::ThreadSample { .. }
        | ClientRequest::ThreadGuardianReview { .. }
        | ClientRequest::ReviewStart { .. }
        | ClientRequest::ThreadCompactStart { .. }
        | ClientRequest::ThreadShellCommand { .. }
        | ClientRequest::ThreadQueueStart { .. }
        | ClientRequest::ThreadRealtimeStart { .. } => Request::TurnWork,
        _ => Request::Other,
    }
}

impl MessageProcessor {
    pub(super) fn request_admission(
        &self,
        request: &ClientRequest,
        owner: Option<TurnPermit>,
    ) -> Result<(Option<TurnPermit>, bool), JSONRPCErrorError> {
        // The writer already admitted this request. A global check could reject it during handoff.
        if let Some(permit) = owner {
            return Ok((Some(permit), false));
        }
        let Some(plan) = operation(request).classify(|| self.turn_admission.rolling()) else {
            return Ok((None, false));
        };
        Ok((Some(self.admit_gate(plan.gate)?), plan.recheck))
    }

    pub(super) fn recheck(&self, request: &ClientRequest) -> Result<TurnPermit, JSONRPCErrorError> {
        self.admit_gate(operation(request).execution_gate())
    }

    fn admit_gate(&self, gate: Gate<'_>) -> Result<TurnPermit, JSONRPCErrorError> {
        match gate {
            Gate::Global => self.turn_admission.admit(),
            Gate::DuringUpdate => self.turn_admission.admit_during_update(),
            Gate::Resume(thread) => match ThreadId::from_string(thread) {
                Ok(id) => self.turn_admission.admit_local(id, ChatRequest::Continue),
                // Clients can resume from a path or history without a thread ID.
                Err(_) => self.turn_admission.admit_during_update(),
            },
            Gate::Start(id) => self.admit_chat(id, ChatRequest::Start),
            Gate::Continue(id) => self.admit_chat(id, ChatRequest::Continue),
        }
    }

    fn admit_chat(
        &self,
        thread_id: &str,
        kind: ChatRequest,
    ) -> Result<TurnPermit, JSONRPCErrorError> {
        let id = ThreadId::from_string(thread_id)
            .map_err(|err| invalid_request(format!("invalid thread id: {err}")))?;
        self.turn_admission.admit_local(id, kind)
    }

    pub(super) fn serialization_scope(
        &self,
        request: &ClientRequest,
        session: &ConnectionSessionState,
    ) -> Option<ClientRequestSerializationScope> {
        // A local read must not queue behind a terminal's online workspace check.
        if self.account_processor.local_startup_read(
            session.app_server_client_name(),
            request,
            &session.startup_account,
        ) {
            return None;
        }
        request.serialization_scope()
    }
}
