// [ag] A conversation keeps its latest suggestion even when Codex replaces the composer.
use super::SuggestionRequest;
use crate::AppServerTarget;
use crate::app::App;
use crate::app::resume_preparation::BackendSettings;
use crate::backend_id::BackendId;
use crate::chatwidget::ChatWidget;
use codex_app_server_client::RemoteAppServerEndpoint;
use codex_prompt_suggestions::Finish;
use codex_prompt_suggestions::Start;
pub(in crate::app) use codex_prompt_suggestions::TurnSuggestion;
use codex_prompt_suggestions::background::Cache;
use codex_prompt_suggestions::background::Request;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use std::io;
use std::path::Path;
use std::path::PathBuf;

// BackendId changes on restart. Local daemon and embedded clients share saved threads.
pub(in crate::app) fn namespace(target: &AppServerTarget) -> String {
    match target {
        AppServerTarget::Embedded | AppServerTarget::LocalDaemon { .. } => "local".into(),
        AppServerTarget::Cloud => "cloud".into(),
        AppServerTarget::Remote { endpoint } => {
            let address = match endpoint {
                RemoteAppServerEndpoint::WebSocket { websocket_url, .. } => {
                    websocket_url.as_bytes()
                }
                RemoteAppServerEndpoint::UnixSocket { socket_path } => {
                    socket_path.as_os_str().as_encoded_bytes()
                }
            };
            format!("remote-{:x}", Sha256::digest(address))
        }
    }
}

async fn read(path: &Path) -> io::Result<Option<TurnSuggestion>> {
    match tokio::fs::read(path).await {
        Ok(bytes) => TurnSuggestion::decode(path, &bytes).map(Some),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

async fn save(saved: &TurnSuggestion) {
    let Some(path) = saved.path() else {
        return;
    };
    if let Err(err) = write_cache(path.to_owned(), saved).await {
        tracing::warn!(%err, "could not save prompt suggestion for resume");
    }
}

async fn write_cache(path: PathBuf, value: &impl Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    tokio::task::spawn_blocking(move || write_cache_bytes(&path, &bytes))
        .await
        .map_err(io::Error::other)?
}

pub(in crate::app) fn write_cache_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing cache directory"))?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.persist(path)?;
    Ok(())
}

impl App {
    pub(super) async fn begin_suggestion(
        &mut self,
        backend: BackendId,
        request: &SuggestionRequest,
        temporary_side: bool,
        background_backend: Option<&BackendSettings>,
    ) -> Option<&ChatWidget> {
        let key = backend.thread(request.thread_id);
        // [ag] A different conversation can have focus by the time the request starts.
        let Some(view) = self.thread_views.get_mut(key) else {
            request.cancellation.cancel();
            return None;
        };
        let (target, settings) = match background_backend {
            Some(backend) => (&backend.target, &backend.local_settings),
            None => (&self.app_server_target, &self.local_settings),
        };
        let widget = &mut view.chat_widget;
        let policy = Request {
            same_thread: widget.thread_id() == Some(request.thread_id),
            model_available: widget.background_model_available(),
            manual: request.manual,
            automatic_enabled: settings.tui.prompt_suggestions_enabled(),
            temporary_side,
            ephemeral: widget.config_ref().ephemeral,
        };
        let Some(cache) = policy.cache(self.threads.fork.suggestions.contains_key(&key)) else {
            request.cancellation.cancel();
            return None;
        };
        let path = matches!(cache, Cache::Persistent { .. }).then(|| {
            settings
                .codex_home
                .as_path()
                .join("prompt-suggestions")
                .join(namespace(target))
                .join(format!("{}.json", request.thread_id))
        });
        use codex_suggestion_state::CachePreparation;

        match codex_suggestion_state::prepare_cache(
            request.manual,
            || widget.take_stash_refresh(),
            matches!(cache, Cache::Persistent { load: true }),
        ) {
            CachePreparation::Replace => {
                self.threads
                    .fork
                    .suggestions
                    .insert(key, TurnSuggestion::new(request, path.clone()));
            }
            CachePreparation::Load => {
                if let Some(path) = &path {
                    match read(path).await {
                        Ok(Some(saved)) => {
                            self.threads.fork.suggestions.insert(key, saved);
                        }
                        Ok(None) => {}
                        Err(err) => tracing::warn!(%err, "could not read saved prompt suggestion"),
                    }
                }
            }
            CachePreparation::Reuse => {}
        }
        let saved = self
            .threads
            .fork
            .suggestions
            .entry(key)
            .or_insert_with(|| TurnSuggestion::new(request, path));
        match saved.begin(request) {
            Start::Generate => return Some(widget),
            Start::Attach(pending) => widget.attach_prompt_suggestion(pending),
            Start::Cached(text) => widget.apply_prompt_suggestion(request, text),
            Start::Wait => {}
        }
        None
    }

    pub(in crate::app) async fn dismiss_prompt_suggestion(
        &mut self,
        backend: BackendId,
        request: &SuggestionRequest,
    ) {
        if let Some(saved) = self
            .threads
            .fork
            .suggestions
            .get_mut(&backend.thread(request.thread_id))
            && saved.dismiss(request)
        {
            save(saved).await;
        }
    }

    pub(in crate::app) async fn finish_prompt_suggestion(
        &mut self,
        backend: BackendId,
        request: &SuggestionRequest,
        text: Option<String>,
    ) {
        let key = backend.thread(request.thread_id);
        let Some(saved) = self.threads.fork.suggestions.get_mut(&key) else {
            return;
        };
        match saved.finish(request, text.as_deref()) {
            Finish::Ignore => return,
            Finish::Save => save(saved).await,
            Finish::Apply => {}
        }
        if let Some(view) = self.thread_views.get_mut(key) {
            view.chat_widget.apply_prompt_suggestion(request, text);
        }
    }
}
