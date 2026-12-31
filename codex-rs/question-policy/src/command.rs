//! [ag] Select local command proposals and bind them to their original approval request.

use codex_protocol::approvals::ExecApprovalKind;
use codex_protocol::approvals::ExecApprovalRequestEvent;
use codex_protocol::models::SandboxPermissions;

/// Both preparation and launch require a fresh decision about the command itself.
#[derive(Clone, Copy)]
pub struct Launch {
    pub needs_approval: bool,
    pub network: bool,
    pub shell_snapshot: bool,
}

impl Launch {
    pub fn can_review(self) -> bool {
        self.needs_approval && !self.network && !self.shell_snapshot
    }
}

#[derive(Clone, Copy)]
pub struct Proposal {
    pub launch: Launch,
    pub remote: bool,
    pub network_policy: bool,
    pub preapproved: bool,
    pub additional_permissions: bool,
    pub sandbox: SandboxPermissions,
    pub completion_timeout: bool,
    pub tty: bool,
    pub login_shell: bool,
    pub same_directory: bool,
    pub non_root: bool,
}

impl Proposal {
    pub fn can_prepare(self) -> bool {
        self.launch.can_review()
            && !self.remote
            && !self.network_policy
            && !self.preapproved
            && !self.additional_permissions
            && self.sandbox == SandboxPermissions::RequireEscalated
            && !self.completion_timeout
            && !self.tty
            && !self.login_shell
            && self.same_directory
            && !self.non_root
    }
}

pub(super) fn initial_request(request: &ExecApprovalRequestEvent) -> bool {
    request.approval_id.is_none()
        && request.network_approval_context.is_none()
        && request.additional_permissions.is_none()
}

/// Binding checks the proposed command. Transfer checks the saved review context separately.
pub fn binds(call: &str, command: &[String], request: &ExecApprovalRequestEvent) -> bool {
    call == request.call_id
        && command == request.command
        && request.kind == ExecApprovalKind::Command
        && initial_request(request)
}
