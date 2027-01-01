//! [ag] Select idle workers that can be unloaded and enforce the residency limit.

use codex_protocol::protocol::AgentStatus;

pub fn idle_status(status: &AgentStatus) -> bool {
    matches!(
        status,
        AgentStatus::PendingInit
            | AgentStatus::Completed(_)
            | AgentStatus::Errored(_)
            | AgentStatus::Interrupted
    )
}

pub fn may_unload_new_worker(status: &AgentStatus) -> bool {
    !matches!(status, AgentStatus::PendingInit)
}

pub fn occupied_slots(residents: usize, pending: usize) -> usize {
    residents + pending
}

pub fn check_limit(limit: usize, occupied: usize) -> Result<(), String> {
    if limit < occupied {
        return Err(format!(
            "The limit must be at least {occupied} to cover loaded and pending subagents, including idle workers."
        ));
    }
    Ok(())
}
