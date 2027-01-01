use codex_core::config::Config;
use codex_features::Feature;
use codex_models_manager::manager::RefreshStrategy;

pub(crate) fn refresh_strategy(
    local_startup: bool,
    supports_local: impl FnOnce() -> bool,
) -> RefreshStrategy {
    if local_startup && supports_local() {
        RefreshStrategy::Offline
    } else {
        RefreshStrategy::OnlineIfUncached
    }
}

pub(super) fn verifies_api_key(uses_environment_key: bool, refresh: RefreshStrategy) -> bool {
    uses_environment_key && refresh != RefreshStrategy::InMemory
}

pub(super) fn requires_new_manager(config: &Config, previous: &Config) -> bool {
    config.model_provider_id != previous.model_provider_id
        || config.model_provider != previous.model_provider
        || config.model_catalog != previous.model_catalog
        || config.features.enabled(Feature::RuntimeAgentInstances)
            != previous.features.enabled(Feature::RuntimeAgentInstances)
        || config.runtime_auth_mode != previous.runtime_auth_mode
}

pub(super) fn delay_notification(
    provider: &str,
    previous_provider: &str,
    refresh_pending: impl FnOnce() -> bool,
    needs_initialization: impl FnOnce() -> bool,
) -> bool {
    provider == previous_provider && refresh_pending() && needs_initialization()
}
