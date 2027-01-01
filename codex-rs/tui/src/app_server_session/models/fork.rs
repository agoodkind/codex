//! [ag] Fork additions to `models`.

use super::*;
use crate::app_event::PickerProvider;

enum PickerScope {
    Conversation {
        active: String,
        replace_missing: bool,
    },
    Settings,
    Team,
}

impl AppServerSession {
    pub(crate) fn picker_eligible(
        provider: &codex_app_server_protocol::ModelProviderSummary,
    ) -> bool {
        use codex_app_server_protocol::GatewayAuth;
        use codex_app_server_protocol::ProviderSettings;

        matches!(
            provider.settings,
            ProviderSettings::OpenAi
                | ProviderSettings::CustomGateway {
                    auth: GatewayAuth::EnvironmentVariable { .. }
                        | GatewayAuth::ExternallyConfigured { env_key: Some(_) },
                }
        )
    }
}

impl AppServerSession {
    pub(crate) fn list_provider_models(
        &self,
        provider: String,
    ) -> impl Future<Output = Result<Vec<ModelPreset>, TypedRequestError>> + Send + 'static + use<>
    {
        list(
            self.thread_params_mode,
            self.request_handle(),
            RequestId::String(Uuid::new_v4().to_string()),
            Some(provider),
            ModelQuery::Refresh,
            None,
        )
    }

    // [ag] The regular model request still refreshes the active provider.
    pub(crate) fn fetch_picker_providers(
        &self,
        request_id: Uuid,
        active: &str,
        replace_missing: bool,
        tx: AppEventSender,
    ) {
        self.fetch_model_picker_catalogs(
            request_id,
            PickerScope::Conversation {
                active: active.to_owned(),
                replace_missing,
            },
            tx,
        );
    }

    pub(crate) fn fetch_team_model_providers(&self, request_id: Uuid, tx: AppEventSender) {
        self.fetch_model_picker_catalogs(request_id, PickerScope::Team, tx);
    }

    pub(crate) fn fetch_settings_model_providers(&self, request_id: Uuid, tx: AppEventSender) {
        self.fetch_model_picker_catalogs(request_id, PickerScope::Settings, tx);
    }

    fn fetch_model_picker_catalogs(
        &self,
        request_id: Uuid,
        scope: PickerScope,
        tx: AppEventSender,
    ) {
        use tokio::time::timeout;
        let mode = self.thread_params_mode;
        let handle = self.request_handle();
        tokio::spawn(async move {
            let providers = timeout(
                Duration::from_secs(5),
                crate::app::provider::rpc::list_providers(&handle),
            )
            .await;
            let mut labels = Vec::new();
            if let Ok(Ok(page)) = providers
                && (page.supports_provider_switch || matches!(scope, PickerScope::Team))
            {
                for provider in page.data {
                    if Self::picker_eligible(&provider) {
                        labels.push(PickerProvider {
                            id: provider.id,
                            name: provider.name,
                            account: provider.group.zip(provider.account).map(
                                |(group, account)| {
                                    (group.trim().to_owned(), account.trim().to_owned())
                                },
                            ),
                        });
                    }
                }
                if let PickerScope::Conversation {
                    active,
                    replace_missing,
                } = &scope
                {
                    labels = codex_settings::picker::selectable_providers(
                        labels,
                        active,
                        *replace_missing,
                    );
                }
            }
            let others = labels
                .iter()
                .filter(|entry| match &scope {
                    PickerScope::Conversation { active, .. } => &entry.id != active,
                    PickerScope::Settings | PickerScope::Team => true,
                })
                .map(|entry| entry.id.clone())
                .collect::<Vec<_>>();
            tx.send(AppEvent::ProviderModels {
                request_id,
                providers: labels,
            });
            for provider in others {
                let tx = tx.clone();
                let models = list(
                    mode,
                    handle.clone(),
                    RequestId::String(Uuid::new_v4().to_string()),
                    Some(provider.clone()),
                    ModelQuery::Refresh,
                    None,
                );
                tokio::spawn(async move {
                    let result = match timeout(Duration::from_secs(10), models).await {
                        Err(_) => Err("Model discovery timed out.".into()),
                        Ok(Err(_)) => Err("Check the API key and model list.".into()),
                        Ok(Ok(models)) => Ok(models),
                    };
                    tx.send(AppEvent::ProviderModelsLoaded {
                        request_id,
                        provider,
                        result,
                    });
                });
            }
        });
    }
}
