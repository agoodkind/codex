//! [ag] Named API keys, and model settings from the provider's configuration.

use crate::auth::auth_manager_for_provider;
use codex_login::AuthManager;
use codex_login::AuthRuntimeConfig;
use codex_model_provider_info::ModelProviderInfo;
use codex_models_manager::manager::models_from_ids;
use codex_protocol::openai_models::ModelInfo;
use codex_protocol::openai_models::ReasoningEffortPreset;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Weak;

// Keep the same owner while a request or connection still uses this key.
// Retain only runtime settings from the login manager for a named key.
#[derive(Clone, Debug)]
pub(crate) enum ProviderAuthSource {
    Fixed(Option<Arc<AuthManager>>),
    NamedKey {
        runtime: AuthRuntimeConfig,
        owners: Arc<Mutex<Vec<Weak<AuthManager>>>>,
    },
}

impl ProviderAuthSource {
    pub(super) fn new(manager: Option<Arc<AuthManager>>, info: &ModelProviderInfo) -> Self {
        match (info.env_key.as_ref(), manager) {
            (Some(_), Some(manager)) => Self::NamedKey {
                runtime: manager.runtime_config(),
                owners: Arc::default(),
            },
            (_, manager) => Self::Fixed(auth_manager_for_provider(manager, info)),
        }
    }

    pub(crate) fn manager(&self, info: &ModelProviderInfo) -> Option<Arc<AuthManager>> {
        let (runtime, owners) = match self {
            Self::Fixed(manager) => return manager.clone(),
            Self::NamedKey { runtime, owners } => (runtime, owners),
        };
        let key = info.api_key().ok()??;
        let mut owners = owners
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        owners.retain(|owner| owner.strong_count() != 0);
        if let Some(manager) = owners.iter().filter_map(Weak::upgrade).find(|manager| {
            manager
                .auth_cached()
                .is_some_and(|auth| auth.api_key() == Some(key.as_str()))
        }) {
            return Some(manager);
        }
        let manager = AuthManager::from_api_key(&key, runtime.clone());
        owners.push(Arc::downgrade(&manager));
        Some(manager)
    }
}

// Exact provider settings override both remote and bundled capability metadata.
pub(crate) fn apply_model_settings(provider: &ModelProviderInfo, models: &mut Vec<ModelInfo>) {
    let Some(configured) = &provider.models else {
        return;
    };
    let mut existing: std::collections::HashSet<_> =
        models.iter().map(|model| model.slug.as_str()).collect();
    let missing = configured
        .iter()
        .filter(|model| existing.insert(&model.id))
        .map(|model| model.id.clone());
    let mut additions = models_from_ids(missing).models;
    let offset = models
        .iter()
        .map(|model| model.priority)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    for model in &mut additions {
        model.priority = model.priority.saturating_add(offset);
    }
    models.extend(additions);
    for model in models {
        let Some(settings) = configured
            .iter()
            .find(|entry| entry.id == model.slug)
            .and_then(|entry| entry.reasoning.as_ref())
        else {
            continue;
        };
        model.supported_reasoning_levels = settings
            .reasoning_efforts
            .iter()
            .map(|effort| {
                model
                    .supported_reasoning_levels
                    .iter()
                    .find(|preset| &preset.effort == effort)
                    .cloned()
                    .unwrap_or_else(|| ReasoningEffortPreset {
                        effort: effort.clone(),
                        description: String::new(),
                    })
            })
            .collect();
        model
            .default_reasoning_level
            .clone_from(&settings.default_reasoning_effort);
        if let Some(summaries) = settings.supports_reasoning_summary {
            model.supports_reasoning_summary_parameter = summaries;
        }
    }
}
