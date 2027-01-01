//! [ag] Select the terminal tools that complement the daemon.

pub fn provides_chat_tools(
    server: &str,
    namespace: &str,
    environment: Option<&str>,
    offers: impl FnOnce(&str) -> bool,
) -> bool {
    server == namespace && environment.is_none() && offers("read_thread")
}

// [ag] Omit the nine local chat tools from `codex_tui` when the daemon provides `codex_threads`,
// while keeping `read_thread` when Cloud task routing is active.
pub fn should_include_chat_tool(
    tool_name: &str,
    daemon_chat_tools: bool,
    cloud_task_routing: bool,
) -> bool {
    if !daemon_chat_tools {
        return true;
    }
    tool_name == "read_thread" && cloud_task_routing
}

/// Only the first terminal server can restore callers from the previous CLI.
pub fn claim_launcher(restart_enabled: bool, register: impl FnOnce() -> bool) -> bool {
    restart_enabled && register()
}

#[cfg(test)]
mod tests;
