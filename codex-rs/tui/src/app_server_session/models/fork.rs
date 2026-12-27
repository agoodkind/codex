//! [ag] Fork additions to `models`.

use super::*;
use crate::app_event::PickerProvider;

impl AppServerSession {
    pub(in crate::app_server_session) fn picker_labels(
        page: codex_app_server_protocol::ModelProviderListResponse,
    ) -> Vec<PickerProvider> {
        page.data
            .into_iter()
            .filter(|p| p.eligible_for_picker())
            .map(|provider| PickerProvider {
                id: provider.id,
                name: provider.name,
                account: provider
                    .group
                    .zip(provider.account)
                    .map(|(group, account)| (group.trim().to_owned(), account.trim().to_owned())),
            })
            .collect()
    }

    // [ag] The regular model request still refreshes the active provider.
    pub(crate) fn fetch_picker_providers(
        &self,
        request_id: Uuid,
        active: &str,
        replace_missing: bool,
        tx: AppEventSender,
    ) {
        use std::time::Duration;
        use tokio::time::timeout;

        let mode = self.thread_params_mode;
        let handle = self.request_handle();
        let active = active.to_owned();
        tokio::spawn(async move {
            let providers = timeout(
                Duration::from_secs(5),
                crate::app::provider::rpc::list_providers(&handle),
            )
            .await;
            let mut labels = Vec::new();
            if let Ok(Ok(page)) = providers
                && page.supports_provider_switch
            {
                labels = Self::picker_labels(page);
                if replace_missing {
                    labels.retain(|entry| entry.id != active);
                } else if !labels.iter().any(|entry| entry.id == active) || labels.len() < 2 {
                    labels.clear();
                }
            }
            let others = labels
                .iter()
                .filter(|entry| entry.id != active)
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
