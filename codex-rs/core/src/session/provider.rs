//! [ag] Keep each turn's client, model catalog and provider settings together.

use super::*;
use codex_provider_request::ProviderOwner;
use codex_provider_request::ReasoningLevels;

pub(super) fn seed_effort(config: &mut Arc<Config>, history: &InitialHistory, model: &ModelInfo) {
    if config.model_provider.env_key.is_some() && matches!(history, InitialHistory::New) {
        let config = Arc::make_mut(config);
        config.model_reasoning_effort =
            ReasoningLevels::from(model).for_new_api_key_chat(config.model_reasoning_effort.take());
    }
}

impl Session {
    pub(crate) async fn current_models_manager(&self) -> SharedModelsManager {
        let state = self.state.lock().await;
        Arc::clone(state.session_configuration.models_manager(self))
    }
}

impl SessionConfiguration {
    pub(super) fn provider_owner<'a>(
        &'a self,
        session: &'a Session,
    ) -> ProviderOwner<&'a ModelClient, &'a SharedModelsManager> {
        ProviderOwner::select(
            self.provider_update.as_ref().map(|update| ProviderOwner {
                client: &update.client,
                catalog: &update.catalog,
            }),
            || ProviderOwner {
                client: &session.services.model_client,
                catalog: &session.services.models_manager,
            },
        )
    }

    pub(super) fn model_client<'a>(&'a self, session: &'a Session) -> &'a ModelClient {
        self.provider_owner(session).client
    }

    pub(super) fn models_manager<'a>(&'a self, session: &'a Session) -> &'a SharedModelsManager {
        self.provider_owner(session).catalog
    }

    pub(super) fn apply_turn_extensions(
        &mut self,
        mut extensions: ExtensionDataInit,
        model: Option<&str>,
    ) {
        let provider = extensions.remove::<crate::codex_thread::ProviderUpdate>();
        if !provider
            .as_ref()
            .is_some_and(|update| update.inherit_extensions)
        {
            self.turn_extension_init = extensions;
        }
        if let Some(update) = provider {
            let config = Arc::make_mut(&mut self.original_config_do_not_use);
            config.model_provider_id.clone_from(&update.id);
            config.model_provider = update.provider.info().clone();
            config.model_catalog.clone_from(&update.configured_catalog);
            config.model = model.map(str::to_owned);
            self.provider = Arc::clone(&update.provider);
            self.provider_update = Some(update);
        }
    }

    /// A checkpoint can replace every earlier provider selection record.
    pub(super) fn record_checkpoint(&self, session: &Session, items: &mut [ResponseItemEnvelope]) {
        self.model_client(session)
            .record_provider_replay(&self.original_config_do_not_use.model_provider_id, items);
    }
}
