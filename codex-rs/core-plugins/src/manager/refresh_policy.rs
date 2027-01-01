use super::*;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReconciliationState {
    #[default]
    Idle,
    Running,
    // A cancelled pass may mutate bundles before publication; retry must notify consumers.
    RetryRequired,
    Retrying,
}

impl ReconciliationState {
    pub(super) fn is_running(self) -> bool {
        matches!(self, Self::Running | Self::Retrying)
    }

    pub(super) fn requires_retry(self) -> bool {
        matches!(self, Self::RetryRequired | Self::Retrying)
    }
}
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RemoteInstalledPluginsAuthIdentity {
    auth_mode: Option<AuthMode>,
    account_id: Option<String>,
    chatgpt_user_id: Option<String>,
    is_workspace_account: Option<bool>,
}

impl RemoteInstalledPluginsAuthIdentity {
    pub(crate) fn from_auth(auth: Option<&CodexAuth>) -> Self {
        Self {
            auth_mode: auth.map(CodexAuth::api_auth_mode),
            account_id: auth.and_then(CodexAuth::get_account_id),
            chatgpt_user_id: auth.and_then(CodexAuth::get_chatgpt_user_id),
            is_workspace_account: auth.map(CodexAuth::is_workspace_account),
        }
    }
}

impl NonCuratedCacheRefreshRequest {
    pub(super) fn covers_sources_for(&self, other: &Self) -> bool {
        self.roots == other.roots
            && self.configured_plugin_sources == other.configured_plugin_sources
            && (self.git_mode == other.git_mode || self.git_mode == PluginGitMode::Manual)
    }
}
