//! [ag] Decide which questions can resume after an update and which replies approve a command.

use codex_protocol::approvals::ExecApprovalRequestEvent;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::ReviewDecision;
use codex_protocol::request_permissions::RequestPermissionsEvent;
use codex_protocol::request_user_input::RequestUserInputArgs;
use codex_utils_path_uri::LegacyAppPathString;
use codex_utils_path_uri::PathUri;

pub mod answers;
pub mod command;

#[cfg(test)]
mod tests;

/// The canonical question already records the ID that replies reference.
pub fn is_legacy_question(message: &EventMsg) -> bool {
    matches!(message, EventMsg::AgentMessage(message) if message.questions.is_some())
}

pub fn approves_command(decision: &ReviewDecision) -> bool {
    matches!(
        decision,
        ReviewDecision::Approved
            | ReviewDecision::ApprovedForSession
            | ReviewDecision::ApprovedExecpolicyAmendment { .. }
    )
}

pub fn can_transfer_input(args: &RequestUserInputArgs) -> bool {
    args.is_blocking && args.auto_resolution_ms.is_none()
}

/// A transferred approval must still describe the original call and environment.
pub struct ReviewContext<'a> {
    pub call_id: &'a str,
    pub turn_id: &'a str,
    pub environment_id: &'a str,
    pub cwd: &'a PathUri,
}

impl ReviewContext<'_> {
    fn matches(
        &self,
        call_id: &str,
        turn_id: &str,
        environment_id: Option<&str>,
        cwd: Option<&LegacyAppPathString>,
    ) -> bool {
        call_id == self.call_id
            && turn_id == self.turn_id
            && environment_id == Some(self.environment_id)
            && cwd == Some(&self.cwd.clone().into())
    }

    pub fn can_transfer_command(&self, command: &ExecApprovalRequestEvent) -> bool {
        self.matches(
            &command.call_id,
            &command.turn_id,
            command.environment_id.as_deref(),
            Some(&command.cwd),
        ) && command::initial_request(command)
    }

    pub fn can_transfer_permissions(&self, permissions: &RequestPermissionsEvent) -> bool {
        self.matches(
            &permissions.call_id,
            &permissions.turn_id,
            permissions.environment_id.as_deref(),
            permissions.cwd.as_ref(),
        )
    }
}

pub fn can_resume_review(
    remote_environment: bool,
    has_granted_permissions: impl FnOnce() -> bool,
    strict_auto_review: impl FnOnce() -> bool,
    policy_matches: impl FnOnce() -> bool,
) -> bool {
    !remote_environment && !has_granted_permissions() && !strict_auto_review() && policy_matches()
}
