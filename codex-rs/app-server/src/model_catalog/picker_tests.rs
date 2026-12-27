//! [ag] Exercise concurrent terminal requests and policy changes without contacting providers.

use super::*;
use crate::models_refresh_worker::test_thread_manager;
use codex_http_client::HttpClientFactory;
use codex_models_manager::manager::ModelsEndpointClient;
use codex_models_manager::manager::ModelsEndpointFuture;
use codex_models_manager::manager::ModelsEndpointResponse;
use codex_models_manager::manager::OpenAiModelsManager;
use codex_models_manager::manager::models_from_ids;
use codex_protocol::error::Result as CoreResult;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use pretty_assertions::assert_eq;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use tokio::sync::Notify;

fn launch(value: &str) -> EnvironmentSnapshot {
    EnvironmentSnapshot::from_vars(HashMap::from([("PICKER_KEY".into(), value.into())]))
}

const PROVIDERS: &str = r#"
[model_providers.work]
name = "Work"
base_url = "https://work.invalid/v1"
env_key = "PICKER_KEY"
discover_models = false
models = [{ id = "first" }]

[model_providers.unavailable]
name = "Unavailable"
base_url = "https://unavailable.invalid/v1"
env_key = "MISSING_PICKER_KEY"
discover_models = false
models = [{ id = "other" }]
"#;

async fn catalog(home: &tempfile::TempDir) -> anyhow::Result<ModelCatalog> {
    std::fs::write(home.path().join("config.toml"), PROVIDERS)?;
    let manager = ConfigManager::without_managed_config_for_tests(home.path().to_path_buf());
    let config = Arc::new(manager.load_non_project_config().await?);
    let auth = codex_login::AuthManager::shared_from_config(config.as_ref(), false).await?;
    let threads = test_thread_manager(&config, None, auth);
    let catalog = ModelCatalog::new(manager, None, config, threads);
    catalog.picker.get_or_init(Default::default);
    Ok(catalog)
}

#[tokio::test]
async fn ag_warm_picker_checks_launch_credentials_and_provider_edits() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let catalog = catalog(&home).await?;
    let picker = catalog.picker.get().unwrap();
    launch("first")
        .scope(catalog.refresh_picker(picker))
        .await?;
    let read = || catalog.ready_picker_models(["work", "unavailable"].into_iter());
    let ready = launch("first").scope(read()).await;
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].1[0].model, "first");
    assert!(launch("second").scope(read()).await.is_empty());
    std::fs::write(
        home.path().join("config.toml"),
        PROVIDERS.replace("first", "second"),
    )?;
    assert!(launch("first").scope(read()).await.is_empty());
    launch("first")
        .scope(catalog.refresh_picker(picker))
        .await?;
    assert_eq!(launch("first").scope(read()).await[0].1[0].model, "second");
    catalog.invalidate_if_current_provider("work").await;
    assert!(launch("first").scope(read()).await.is_empty());
    Ok(())
}

#[derive(Debug, Default)]
struct Endpoint {
    calls: AtomicUsize,
    started: Notify,
    release: Notify,
}

impl ModelsEndpointClient for Endpoint {
    fn identity(&self) -> Option<String> {
        Some("work".into())
    }

    fn auth_requires_resolution(&self) -> bool {
        false
    }

    fn has_command_auth(&self) -> bool {
        false
    }

    fn supports_gateway_catalog(&self) -> bool {
        true
    }

    fn uses_codex_backend(&self) -> ModelsEndpointFuture<'_, bool> {
        Box::pin(std::future::ready(false))
    }

    fn list_models<'a>(
        &'a self,
        _: &'a str,
        _: HttpClientFactory,
    ) -> ModelsEndpointFuture<'a, CoreResult<ModelsEndpointResponse>> {
        Box::pin(async move {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                self.started.notify_one();
                self.release.notified().await;
            }
            Ok(ModelsEndpointResponse {
                models: models_from_ids(["discovered".to_string()]).models,
                etag: None,
                identity: self.identity().unwrap(),
            })
        })
    }
}

#[tokio::test]
async fn ag_daemon_discovery_serves_concurrent_pickers_without_blocking_bootstrap()
-> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let catalog = catalog(&home).await?;
    let picker = catalog.picker.get().unwrap();
    let endpoint = Arc::new(Endpoint::default());
    let config = Arc::new(
        catalog
            .config_manager
            .load_non_project_config_with_provider(Some("work"))
            .await?,
    );
    let manager =
        OpenAiModelsManager::with_settings(ModelCatalogSettings::default(), endpoint.clone(), None)
            .with_provider_catalog();
    launch("work")
        .scope(async {
            picker.lock().await.insert(
                "work".into(),
                Arc::new(ProviderCatalog {
                    identity_digest: identity_digest(&config)?,
                    config: Arc::clone(&config),
                    manager: Arc::new(manager),
                    refresh: Mutex::default(),
                }),
            );
            let mut warm = Box::pin(catalog.refresh_picker(picker));
            tokio::select! {
                result = &mut warm => panic!("expected outstanding provider discovery, got {result:?}"),
                _ = endpoint.started.notified() => {}
            }
            let clients = async {
                let ready = catalog.ready_picker_models(["work"].into_iter()).await;
                assert!(ready.is_empty());
                let mut first = Box::pin(catalog.picker_models(&config));
                let mut second = Box::pin(catalog.picker_models(&config));
                assert!(futures::poll!(&mut first).is_pending());
                assert!(futures::poll!(&mut second).is_pending());
                endpoint.release.notify_one();
                for result in [first.await, second.await] {
                    assert_eq!(result.unwrap()?.first().unwrap().model, "discovered");
                }
                Ok::<_, io::Error>(())
            };
            tokio::try_join!(warm, clients)?;
            let ready = catalog.ready_picker_models(["work"].into_iter()).await;
            assert_eq!(ready[0].1[0].model, "discovered");
            assert_eq!(endpoint.calls.load(Ordering::SeqCst), 1);
            Ok::<_, anyhow::Error>(())
        })
        .await
}
