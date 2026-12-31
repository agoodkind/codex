//! [ag] Select desktop tool hosts and decide when MCP clients need new launch settings.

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
