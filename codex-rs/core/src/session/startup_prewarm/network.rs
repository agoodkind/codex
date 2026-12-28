//! Identify speculative model setup without changing regular requests.

/// Use the local model catalog for this startup while workspace verification runs.
pub struct LocalStartupCatalog;

impl LocalStartupCatalog {
    pub fn applies(config: &crate::config::Config) -> bool {
        config.model_provider_id == codex_model_provider_info::OPENAI_PROVIDER_ID
            && codex_model_provider::provider_uses_first_party_auth_path(&config.model_provider)
            && config.model_provider.supports_codex_backend_routes()
    }
}

tokio::task_local! {
    static STARTUP_PREWARM: ();
}

pub(super) async fn prewarm<F: Future>(request: F) -> F::Output {
    STARTUP_PREWARM.scope((), request).await
}

pub fn in_startup_prewarm() -> bool {
    STARTUP_PREWARM.try_with(|_| ()).is_ok()
}
