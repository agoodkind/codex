//! [ag] Consume each daemon startup result on the connection that requested it.

use super::*;
use crate::app_event::AppEvent;
use crate::app_event::PickerProvider;
use crate::app_event_sender::AppEventSender;
use crate::config_update::EffectiveConfig;
use codex_app_server_protocol::HooksListEntry;
use codex_app_server_protocol::TuiBootstrapParams;
use codex_app_server_protocol::TuiBootstrapResponse;
use codex_protocol::config_types::CollaborationModeMask;
use std::path::Path;

#[cfg(test)]
mod tests;

pub(super) type Inputs = (
    models::StartupModels,
    Option<ConfigRequirementsReadResponse>,
    Vec<CollaborationModeMask>,
);

#[derive(Default)]
pub(super) struct Startup {
    pub(super) inputs: Option<Inputs>,
    settings: Option<EffectiveConfig>,
    available_tool_namespace: Option<PathBuf>,
    account: Option<GetAccountResponse>,
    picker: Option<InitialPicker>,
}

struct InitialPicker {
    created: tokio::time::Instant,
    active: String,
    labels: Vec<PickerProvider>,
    ready: Vec<(String, Vec<ModelPreset>)>,
    pending: Vec<(String, RemoteHandle<Result<Vec<ModelPreset>, String>>)>,
}

impl AppServerSession {
    pub(crate) async fn prefetch_startup(
        &mut self,
        config: &Config,
        local_daemon: bool,
        fresh: bool,
        mut account: Option<GetAccountResponse>,
        check_guidance: bool,
    ) -> Result<(Option<AppServerBootstrap>, HooksListEntry, bool)> {
        let guidance = self.request_handle();
        let startup = async {
            let hooks = if local_daemon {
                self.prepare_daemon_startup(config.cwd.as_path(), fresh, &mut account)
                    .await?
            } else {
                None
            };
            if hooks.is_none() {
                self.prefetch_model_list(&config.model_provider_id);
            }
            let handle = self.request_handle();
            let (bootstrap, inventory) = tokio::join!(
                async {
                    if fresh {
                        return Ok(None);
                    }
                    match account {
                        Some(account) => {
                            self.bootstrap_with_account(config, account).await.map(Some)
                        }
                        None => self.bootstrap(config).await.map(Some),
                    }
                },
                async {
                    match hooks {
                        Some(entry) => entry,
                        None => {
                            crate::load_startup_hooks_review_entry(handle, config.cwd.to_path_buf())
                                .await
                        }
                    }
                }
            );
            Ok::<_, color_eyre::Report>((bootstrap, inventory))
        };
        let (startup, show_guidance) = tokio::join!(Box::pin(startup), async {
            check_guidance && crate::check_gov_cloud(guidance).await
        });
        let (bootstrap, inventory) = startup?;
        Ok((bootstrap?, inventory, show_guidance))
    }

    async fn prepare_daemon_startup(
        &mut self,
        cwd: &Path,
        fresh: bool,
        account: &mut Option<GetAccountResponse>,
    ) -> Result<Option<HooksListEntry>> {
        if self.has_daemon_provider_override() {
            return Ok(None);
        }
        let request_id = self.next_request_id();
        let request = ClientRequest::TuiBootstrap {
            request_id,
            params: TuiBootstrapParams {
                cwd: cwd.display().to_string(),
                include_layers: fresh,
                include_account: account.is_none(),
            },
        };
        let response: TuiBootstrapResponse = match self.request_handle.request_typed(request).await
        {
            Ok(response) => response,
            Err(err) if is_method_not_found(&err) => return Ok(None),
            Err(err) => return Err(bootstrap_request_error("tui/bootstrap failed", err)),
        };
        let hooks = response.hooks.data.into_iter().next().ok_or_else(|| {
            color_eyre::eyre::eyre!("Missing hook inventory for {}", cwd.display())
        })?;
        let settings = EffectiveConfig {
            config: response.settings.config,
            layers: response
                .settings
                .layers
                .map(|layers| {
                    layers
                        .into_iter()
                        .map(serde_json::to_value)
                        .collect::<serde_json::Result<Vec<_>>>()
                })
                .transpose()?,
        };
        let active = response.providers.default_provider_id.clone();
        let mut ready = response.ready;
        let supports_switch = response.providers.supports_provider_switch;
        let labels = Self::picker_labels(response.providers);
        let mut picker = None;
        if supports_switch && labels.len() > 1 && labels.iter().any(|p| p.id == active) {
            let mut initial = InitialPicker {
                created: tokio::time::Instant::now(),
                active: active.clone(),
                labels,
                ready: Vec::new(),
                pending: Vec::new(),
            };
            for entry in &initial.labels {
                if entry.id == active {
                    continue;
                }
                if let Some(models) = ready.remove(&entry.id) {
                    initial.ready.push((
                        entry.id.clone(),
                        models
                            .data
                            .into_iter()
                            .map(model_preset_from_api_model)
                            .collect(),
                    ));
                } else {
                    let models = self.list_provider_models(entry.id.clone());
                    let (request, result) = async move {
                        match tokio::time::timeout(Duration::from_secs(10), models).await {
                            Ok(Ok(models)) => Ok(models),
                            Ok(Err(_)) => Err("Check the API key and model list.".into()),
                            Err(_) => Err("Model discovery timed out.".into()),
                        }
                    }
                    .remote_handle();
                    tokio::spawn(request);
                    initial.pending.push((entry.id.clone(), result));
                }
            }
            picker = Some(initial);
        }
        let models = models::StartupModels {
            provider: Some(active),
            models: response
                .models
                .data
                .into_iter()
                .map(model_preset_from_api_model)
                .collect(),
        };
        // The initial MCP setup and the UI read the same workspace settings.
        // Thread creation still checks again before applying tool overrides.
        let available_tool_namespace = (fresh
            && settings
                .config
                .additional
                .get("mcp_servers")
                .is_none_or(|servers| {
                    servers
                        .as_object()
                        .is_some_and(|table| !table.contains_key(crate::dynamic_tools::NAMESPACE))
                }))
        .then(|| cwd.to_path_buf());
        self.fork.startup = Startup {
            available_tool_namespace,
            settings: Some(settings),
            account: account.take().or(response.account),
            inputs: Some((
                models,
                Some(*response.requirements),
                crate::collaboration_modes::from_response(response.modes),
            )),
            picker,
        };
        Ok(Some(hooks))
    }

    pub(super) async fn startup_account_or_read(
        &mut self,
        config: &Config,
    ) -> Result<GetAccountResponse> {
        match self.fork.startup.account.take() {
            Some(account) => Ok(account),
            None => self.read_startup_account(config).await,
        }
    }

    pub(super) fn take_startup_namespace_check(&mut self, cwd: &Path) -> bool {
        self.fork.startup.available_tool_namespace.take().as_deref() == Some(cwd)
    }

    pub(crate) fn take_startup_settings(&mut self) -> Option<EffectiveConfig> {
        self.fork.startup.settings.take()
    }

    pub(crate) fn open_initial_picker(
        &mut self,
        request_id: Uuid,
        active: &str,
        tx: AppEventSender,
    ) -> bool {
        let Some(initial) = self.fork.startup.picker.take() else {
            return false;
        };
        // Limit reuse to the initial interaction. Later opens need current account settings.
        if active != initial.active || initial.created.elapsed() >= Duration::from_secs(10) {
            return false;
        }
        tx.send(AppEvent::ProviderModels {
            request_id,
            providers: initial.labels,
        });
        for (provider, models) in initial.ready {
            tx.send(AppEvent::ProviderModelsLoaded {
                request_id,
                provider,
                result: Ok(models),
            });
        }
        for (provider, result) in initial.pending {
            let tx = tx.clone();
            tokio::spawn(async move {
                tx.send(AppEvent::ProviderModelsLoaded {
                    request_id,
                    provider,
                    result: result.await,
                });
            });
        }
        true
    }
}
