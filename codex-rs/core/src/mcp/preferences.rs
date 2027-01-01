//! [ag] Resolve plugin preferences separately from runtime discovery.

use super::McpServerRegistration;
use super::PluginEnablement;

pub(super) enum OrderedMcpOverlay {
    Set(Box<McpServerRegistration>),
    Remove {
        contributor_id: &'static str,
        contribution_order: usize,
        name: String,
    },
}

pub(super) struct PluginPreference {
    pub(super) disabled_for_thread: bool,
    disabled_for_installation: bool,
    excluded_by_plugin_id: bool,
    pub(super) excluded_by_caller: bool,
}

impl PluginPreference {
    pub(super) fn new(
        enabled: PluginEnablement,
        plugin_id: &str,
        identity: &str,
        exclusions: &[String],
        legacy_thread_disables_plugin: impl FnOnce() -> bool,
    ) -> Self {
        let disabled_for_thread =
            enabled == PluginEnablement::DisabledForThread || legacy_thread_disables_plugin();
        let disabled_for_installation = enabled == PluginEnablement::DisabledForInstallation;
        let excluded_by_plugin_id = exclusions.iter().any(|id| id == plugin_id);
        Self {
            disabled_for_thread,
            disabled_for_installation,
            excluded_by_plugin_id,
            excluded_by_caller: excluded_by_plugin_id || exclusions.iter().any(|id| id == identity),
        }
    }

    pub(super) fn skip_registration(&self) -> bool {
        (self.disabled_for_thread || self.disabled_for_installation) && !self.excluded_by_plugin_id
    }
}
