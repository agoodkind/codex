//! [ag] Select desktop tool hosts and decide when MCP clients need new launch settings.

pub mod chat;
pub mod desktop;
pub mod preferences;
#[cfg(test)]
mod tests;

/// Validate every requested server before replacing any connections.
pub fn inactive_server<Key>(keys: &[Key], active: impl Fn(&Key) -> bool) -> Option<&Key> {
    keys.iter().find(|key| !active(key))
}

pub struct LaunchSettings {
    pub enabled: bool,
    pub local: bool,
    pub host_fallback: bool,
    pub host_owned_apps: bool,
}

impl LaunchSettings {
    /// Apps can gain a token after registration. Check that variable even if the original entry omitted it.
    pub fn needs_refresh(
        &self,
        apps_token_changed: impl FnOnce() -> bool,
        launch_inputs_changed: impl FnOnce() -> bool,
    ) -> bool {
        self.enabled
            && self.local
            && self.host_fallback
            && ((self.host_owned_apps && apps_token_changed()) || launch_inputs_changed())
    }
}

pub struct TaskToolRegistrations<Thread>(std::collections::HashSet<Thread>);

impl<Thread> Default for TaskToolRegistrations<Thread> {
    fn default() -> Self {
        Self(std::collections::HashSet::new())
    }
}

impl<Thread: Copy + Eq + std::hash::Hash> TaskToolRegistrations<Thread> {
    pub fn inherit(&mut self, previous: &Self) {
        self.0.extend(&previous.0);
    }

    pub fn for_attachment(&self, thread: Thread) -> Self {
        let mut registrations = Self::default();
        if self.0.contains(&thread) {
            registrations.0.insert(thread);
        }
        registrations
    }

    pub fn available(
        &self,
        thread: Thread,
        uses_dynamic_mcp: bool,
        persisted: impl FnOnce() -> bool,
    ) -> bool {
        self.0.contains(&thread) || (!uses_dynamic_mcp && persisted())
    }

    pub fn register(&mut self, thread: Thread, uses_dynamic_mcp: bool) -> bool {
        self.0.insert(thread) && !uses_dynamic_mcp
    }
}

pub fn tools_available_after_resume(dynamic_mcp: bool, registered: impl FnOnce() -> bool) -> bool {
    dynamic_mcp || registered()
}

pub fn offers_thread_tool(
    server: &str,
    expected_server: &str,
    thread_environment: bool,
    connected: bool,
    registered: bool,
) -> bool {
    server == expected_server && !thread_environment && connected && registered
}

pub fn task_tool_retry_delays() -> impl Iterator<Item = std::time::Duration> {
    use std::time::Duration;
    std::iter::successors(Some(Duration::from_millis(250)), |delay| {
        Some((*delay * 2).min(Duration::from_secs(4)))
    })
}
