use super::*;

/// Cache policy and live feature state shared by catalogs with different request credentials.
#[derive(Clone, Debug, Default)]
pub struct ModelCatalogSettings {
    pub(super) cache: Option<Arc<dyn ModelsCache>>,
    pub api_key_model_discovery_default: bool,
    pub skip_bundled_seed: bool,
    pub(super) per_key_cache: bool,
    // Before the host publishes a live change, each thread uses its configured default.
    pub(super) live_discovery: Arc<std::sync::Mutex<Option<bool>>>,
}

impl ModelCatalogSettings {
    pub fn disk(codex_home: PathBuf) -> Self {
        Self::with_cache(Arc::new(FileModelsCache::new(
            codex_home.join(MODEL_CACHE_FILE),
            DEFAULT_MODEL_CACHE_TTL,
        )))
    }

    pub fn with_cache(cache: Arc<dyn ModelsCache>) -> Self {
        Self {
            cache: Some(cache),
            ..Self::default()
        }
    }

    pub fn for_api_key(mut self) -> Self {
        self.per_key_cache = true;
        self.skip_bundled_seed = true;
        self
    }

    // [ag] A running provider can change keys after another terminal starts.
    pub(super) fn cache_for(&self, identity: &str) -> Option<Arc<dyn ModelsCache>> {
        let cache = self.cache.as_ref()?;
        if self.per_key_cache {
            cache.for_api_key(identity)
        } else {
            Some(Arc::clone(cache))
        }
    }

    pub fn set_api_key_model_discovery_enabled(&self, enabled: bool) {
        *self
            .live_discovery
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(enabled);
    }

    pub(super) fn api_key_model_discovery_enabled(&self) -> bool {
        self.live_discovery
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .unwrap_or(self.api_key_model_discovery_default)
    }
}
