//! [ag] Keep one catalog per alternate provider in the local daemon.

use super::*;
use crate::models_refresh_worker::MODELS_REFRESH_INTERVAL;
use codex_models_manager::CatalogLookupPurpose;
use codex_models_manager::manager::ModelCatalogSettings;
use futures::future::join_all;
use sha2::Digest;
use sha2::Sha256;
use std::io;
use std::sync::Weak;
use std::time::Duration;
use tokio::sync::OnceCell;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

type Attempt = OnceCell<Result<(), String>>;
pub(super) type PickerCatalogs = Mutex<HashMap<String, Arc<ProviderCatalog>>>;

pub(super) struct ProviderCatalog {
    config: Arc<Config>,
    manager: SharedModelsManager,
    identity_digest: Option<[u8; 32]>,
    refresh: Mutex<Refresh>,
}

#[derive(Default)]
struct Refresh {
    completed: Option<Instant>,
    pending: Weak<Attempt>,
}

// Do not join an in-flight lookup that another terminal started with a
// different key. The manager also checks the complete identity at read time.
fn identity_digest(config: &Config) -> io::Result<Option<[u8; 32]>> {
    Ok(config
        .model_provider
        .api_key()
        .map_err(io::Error::other)?
        .map(|key| Sha256::digest(key.as_bytes()).into()))
}

fn eligible(config: &Config) -> bool {
    let provider = &config.model_provider;
    (config.model_provider_id == OPENAI_PROVIDER_ID || provider.env_key.is_some())
        && !provider.has_command_auth()
        && provider.gateway_oauth.is_none()
}

impl ProviderCatalog {
    fn matches(&self, current: &Config, identity_digest: Option<[u8; 32]>) -> bool {
        self.identity_digest == identity_digest
            && current.model_providers.get(&self.config.model_provider_id)
                == Some(&self.config.model_provider)
            && current.model_catalog == self.config.model_catalog
            && current.runtime_auth_mode == self.config.runtime_auth_mode
            && current.features.enabled(Feature::ApiKeyModelDiscovery)
                == self.config.features.enabled(Feature::ApiKeyModelDiscovery)
            && current.features.enabled(Feature::RuntimeAgentInstances)
                == self.config.features.enabled(Feature::RuntimeAgentInstances)
    }

    fn ready(&self, state: &Refresh) -> bool {
        state
            .completed
            .is_some_and(|at| at.elapsed() < Duration::from_secs(300))
            && !self.manager.needs_initialization()
    }

    fn available(&self) -> bool {
        self.refresh
            .try_lock()
            .is_ok_and(|state| self.ready(&state))
    }

    async fn refresh(&self, catalog: &ModelCatalog, strategy: RefreshStrategy) -> io::Result<()> {
        let attempt = {
            let mut state = self.refresh.lock().await;
            if self.ready(&state)
                && (strategy != RefreshStrategy::Online
                    || state
                        .completed
                        .is_some_and(|at| at.elapsed() < MODELS_REFRESH_INTERVAL))
            {
                return Ok(());
            }
            state.pending.upgrade().unwrap_or_else(|| {
                let attempt = Arc::new(OnceCell::new());
                state.pending = Arc::downgrade(&attempt);
                attempt
            })
        };
        // Waiters share failures too. Dropping the final waiter cancels the
        // operation and leaves the next caller free to retry.
        attempt
            .get_or_init(|| async {
                let result = catalog
                    .list_models_from_snapshot(
                        Arc::clone(&self.config),
                        Arc::clone(&self.manager),
                        strategy,
                    )
                    .await;
                self.refresh.lock().await.completed = result.as_ref().ok().map(|_| Instant::now());
                result.map(|_| ()).map_err(|err| err.to_string())
            })
            .await
            .as_ref()
            .map_err(|message| io::Error::other(message.clone()))
            .copied()
    }

    async fn read(&self, catalog: &ModelCatalog) -> io::Result<Vec<ModelPreset>> {
        catalog
            .list_models_from_snapshot(
                Arc::clone(&self.config),
                Arc::clone(&self.manager),
                RefreshStrategy::InMemory,
            )
            .await
    }
}

impl ModelCatalog {
    pub(super) async fn invalidate_picker(&self, id: Option<&str>) {
        if let Some(picker) = self.picker.get() {
            let mut entries = picker.lock().await;
            match id {
                Some(id) => {
                    entries.remove(id);
                }
                None => entries.clear(),
            }
        }
    }

    async fn picker_entry(
        &self,
        picker: &PickerCatalogs,
        config: &Arc<Config>,
    ) -> io::Result<Arc<ProviderCatalog>> {
        let identity_digest = identity_digest(config)?;
        let mut entries = picker.lock().await;
        let id = &config.model_provider_id;
        if let Some(entry) = entries.get(id)
            && entry.matches(config, identity_digest)
        {
            return Ok(Arc::clone(entry));
        }
        let settings = if config.model_provider.env_key.is_some() {
            ModelCatalogSettings::disk(config.codex_home.to_path_buf())
        } else {
            ModelCatalogSettings::default()
        };
        let manager = self
            .thread_manager
            .temporary_models_manager_for_config(config, &settings);
        let entry = Arc::new(ProviderCatalog {
            config: Arc::clone(config),
            manager,
            identity_digest,
            refresh: Mutex::default(),
        });
        entries.insert(id.clone(), Arc::clone(&entry));
        Ok(entry)
    }

    pub(crate) async fn picker_models(
        &self,
        config: &Arc<Config>,
    ) -> Option<io::Result<Vec<ModelPreset>>> {
        let picker = self.picker.get().filter(|_| eligible(config))?;
        Some(
            async {
                let entry = self.picker_entry(picker, config).await?;
                entry
                    .refresh(self, RefreshStrategy::OnlineIfUncached)
                    .await?;
                entry.read(self).await
            }
            .await,
        )
    }

    pub(crate) async fn ready_picker_models<'a>(
        &self,
        ids: impl Iterator<Item = &'a str>,
    ) -> Vec<(Arc<Config>, Vec<ModelPreset>)> {
        let Some(picker) = self.picker.get() else {
            return Vec::new();
        };
        let candidates: Vec<_> = {
            let Ok(entries) = picker.try_lock() else {
                return Vec::new();
            };
            ids.filter_map(|id| entries.get(id))
                .filter(|entry| entry.available())
                .cloned()
                .collect()
        };
        if candidates.is_empty() {
            return Vec::new();
        }
        let Ok(current) = Box::pin(self.config_manager.load_non_project_config()).await else {
            return Vec::new();
        };
        let reads = candidates.into_iter().filter_map(|entry| {
            let key = identity_digest(&entry.config).ok()?;
            if !entry.matches(&current, key) || !entry.available() {
                return None;
            }
            Some(async move {
                let models = entry.read(self).await.ok()?;
                entry
                    .available()
                    .then(|| (Arc::clone(&entry.config), models))
            })
        });
        join_all(reads).await.into_iter().flatten().collect()
    }

    async fn refresh_picker(&self, picker: &PickerCatalogs) -> io::Result<()> {
        let current = Box::pin(self.config_manager.load_non_project_config()).await?;
        picker.lock().await.retain(|id, _| {
            current.model_providers.contains_key(id) && id != &current.model_provider_id
        });
        let mut requests = Vec::new();
        for (id, info) in &current.model_providers {
            if id != &current.model_provider_id
                && (id == OPENAI_PROVIDER_ID || info.env_key.is_some())
            {
                requests.push(self.refresh_provider(picker, id));
            }
        }
        join_all(requests).await;
        Ok(())
    }

    async fn refresh_provider(&self, picker: &PickerCatalogs, id: &str) {
        let refresh = async {
            let config = Arc::new(
                Box::pin(
                    self.config_manager
                        .load_non_project_config_with_provider(Some(id)),
                )
                .await?,
            );
            if !eligible(&config) || config.model_provider_id != id {
                return Ok(());
            }
            let entry = self.picker_entry(picker, &config).await?;
            entry.refresh(self, RefreshStrategy::Online).await
        };
        match tokio::time::timeout(Duration::from_secs(10), refresh).await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                tracing::warn!(provider = %id, error_kind = ?err.kind(), "cannot refresh provider models")
            }
            Err(_) => tracing::warn!(provider = %id, "provider model discovery timed out"),
        }
    }

    pub(crate) fn warm_picker(self: &Arc<Self>, shutdown: CancellationToken) {
        self.picker.get_or_init(Default::default);
        let catalog = Arc::downgrade(self);
        tokio::spawn(async move {
            let work = async {
                while let Some(catalog) = catalog.upgrade() {
                    let picker = catalog.picker.get().expect("initialized provider catalogs");
                    let refresh =
                        codex_protocol::launch_environment::scope(catalog.refresh_picker(picker));
                    if let Err(err) = CatalogLookupPurpose::Maintenance.scope(refresh).await {
                        tracing::warn!(error_kind = ?err.kind(), "cannot read picker providers");
                    }
                    drop(catalog);
                    tokio::time::sleep(MODELS_REFRESH_INTERVAL).await;
                }
            };
            tokio::select! {
                _ = shutdown.cancelled() => {}
                _ = work => {}
            }
        });
    }
}

#[cfg(test)]
#[path = "picker_tests.rs"]
mod tests;
