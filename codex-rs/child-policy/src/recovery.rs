//! [ag] Verify the identity and execution authority of a recovered temporary worker.

use codex_protocol::SessionId;
use codex_protocol::ThreadId;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::SessionMeta;
use codex_protocol::protocol::ThreadSettingsSnapshot;

pub fn matches_temporary_child(
    metadata: &SessionMeta,
    child_id: ThreadId,
    parent_id: ThreadId,
    session_id: SessionId,
    root_version: Option<MultiAgentVersion>,
) -> bool {
    metadata.id == child_id
        && metadata.session_id == session_id
        && metadata.parent_thread_id == Some(parent_id)
        && metadata.multi_agent_version == root_version
}

pub fn inherits_authority(parent: &ThreadSettingsSnapshot, child: &ThreadSettingsSnapshot) -> bool {
    parent.cwd == child.cwd
        && parent.permission_profile == child.permission_profile
        && parent.approval_policy == child.approval_policy
        && parent.approvals_reviewer == child.approvals_reviewer
}
