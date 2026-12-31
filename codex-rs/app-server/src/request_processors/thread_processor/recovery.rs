//! [ag] Consume private restart settings before configuration loading.

use super::*;
use codex_turn_recovery::ResumeSource;

impl ThreadResumeTarget {
    pub(super) fn resume_source(&self) -> ResumeSource {
        match self {
            Self::Client(_) => ResumeSource::Client,
            Self::DaemonRecovery(_) => ResumeSource::Daemon,
            Self::Update(..) => ResumeSource::Handoff,
        }
    }

    pub(super) fn handoff_effort(&self) -> Option<&Option<ReasoningEffort>> {
        match self {
            Self::Update(_, effort) => Some(effort),
            _ => None,
        }
    }
}

impl ThreadRequestProcessor {
    pub(super) async fn prepare_resume(
        &self,
        target: &ThreadResumeTarget,
        params: &mut ThreadResumeParams,
    ) -> Result<Option<uuid::Uuid>, JSONRPCErrorError> {
        let ticket = params
            .config
            .as_mut()
            .and_then(|config| config.remove("__codex_temporary_restart"))
            .map(|value| {
                serde_json::from_value::<uuid::Uuid>(value)
                    .map_err(|_| invalid_request("Invalid temporary chat restart"))
            })
            .transpose()?;
        if matches!(target, ThreadResumeTarget::Client(_)) {
            self.pending_recovery.wait(&params.thread_id).await;
            if let Some(hint) = params
                .config
                .as_mut()
                .and_then(|config| config.remove("__codex_recover_turn"))
                && let Some(turn) = hint.as_str()
                && params.history.is_none()
                && params.path.is_none()
                && ticket.is_none()
            {
                self.recover_from_history(&params.thread_id, Some(turn))
                    .await;
            }
        }
        Ok(ticket)
    }
}

/// Remote Control connections cannot register local chat tools.
pub(super) async fn restrict_remote_tools(
    state: &ThreadStateManager,
    request: &ConnectionRequestId,
    options: &mut StartThreadOptions,
) {
    if state
        .is_remote_control_connection(request.connection_id)
        .await
    {
        options
            .thread_extension_init
            .insert(crate::daemon_threads::RemoteOnlyThread);
    }
}
