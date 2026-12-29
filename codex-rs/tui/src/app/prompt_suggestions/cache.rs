// [ag] A conversation keeps its latest suggestion even when Codex replaces the composer.
use super::SuggestionRequest;
use crate::AppServerTarget;
use crate::app::App;
use crate::app::resume_preparation::BackendSettings;
use crate::backend_id::BackendId;
use crate::chatwidget::ChatWidget;
use codex_app_server_client::RemoteAppServerEndpoint;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use std::io;
use std::path::Path;
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
pub(in crate::app) struct TurnSuggestion {
    turn_id: Option<String>,
    // The cache stores only automatic results. Manual drafts never overwrite them.
    result: Option<SuggestionResult>,
    #[serde(skip)]
    pending: Option<SuggestionRequest>,
    #[serde(skip)]
    path: Option<PathBuf>,
    // A reattached composer can display a cached result under a new request ID.
    #[serde(skip)]
    request_id: Option<uuid::Uuid>,
}

#[derive(Serialize, Deserialize)]
enum SuggestionResult {
    Ready(String),
    Dismissed,
}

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

impl Drop for TurnSuggestion {
    fn drop(&mut self) {
        if let Some(request) = &self.pending {
            request.cancellation.cancel();
        }
    }
}

impl TurnSuggestion {
    pub(super) fn pending_for(&self, turn_id: Option<&str>) -> Option<SuggestionRequest> {
        self.pending
            .as_ref()
            .filter(|request| {
                !request.manual
                    && self.turn_id.as_deref() == turn_id
                    && !request.cancellation.is_cancelled()
            })
            .cloned()
    }

    fn start(&mut self, request: &SuggestionRequest) {
        if let Some(previous) = self.pending.replace(request.clone()) {
            previous.cancellation.cancel();
        }
        if !request.manual {
            self.request_id = Some(request.id);
        }
    }

    async fn read(path: &Path) -> io::Result<Option<Self>> {
        match tokio::fs::read(path).await {
            Ok(bytes) => {
                let mut saved: Self = serde_json::from_slice(&bytes)?;
                if let Some(SuggestionResult::Ready(text)) = &saved.result
                    && crate::prompt_suggestions::validate_suggestion(text).is_none()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid saved suggestion",
                    ));
                }
                saved.path = Some(path.to_owned());
                Ok(Some(saved))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }

    async fn save(&self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if let Err(err) = write_cache(path, self).await {
            tracing::warn!(%err, "could not save prompt suggestion for resume");
        }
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
        if widget.thread_id() != Some(request.thread_id)
            || !widget.background_model_available()
            || (!request.manual && !settings.tui.prompt_suggestions_enabled())
        {
            request.cancellation.cancel();
            return None;
        }
        let path = (!temporary_side && !widget.config_ref().ephemeral).then(|| {
            settings
                .codex_home
                .as_path()
                .join("prompt-suggestions")
                .join(namespace(target))
                .join(format!("{}.json", request.thread_id))
        });
        if !request.manual
            && !self.threads.fork.suggestions.contains_key(&key)
            && let Some(path) = &path
        {
            match TurnSuggestion::read(path).await {
                Ok(Some(saved)) => {
                    self.threads.fork.suggestions.insert(key, saved);
                }
                Ok(None) => {}
                Err(err) => tracing::warn!(%err, "could not read saved prompt suggestion"),
            }
        }
        let saved = self
            .threads
            .fork
            .suggestions
            .entry(key)
            .or_insert_with(|| TurnSuggestion {
                turn_id: request.turn_id.clone(),
                result: None,
                pending: None,
                path,
                request_id: None,
            });
        if saved.turn_id != request.turn_id {
            saved.turn_id.clone_from(&request.turn_id);
            saved.result = None;
            saved.request_id = None;
        }
        if !request.manual {
            if let Some(pending) = &saved.pending
                && !pending.cancellation.is_cancelled()
                && pending.turn_id == request.turn_id
            {
                if !pending.manual {
                    widget.attach_prompt_suggestion(pending.clone());
                }
                return None;
            }
            if let Some(result) = &saved.result {
                let text = match result {
                    SuggestionResult::Ready(text) => Some(text.clone()),
                    SuggestionResult::Dismissed => None,
                };
                saved.request_id = Some(request.id);
                widget.apply_prompt_suggestion(request, text);
                return None;
            }
        }
        saved.start(request);
        Some(widget)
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
            && saved.turn_id == request.turn_id
            && saved.request_id == Some(request.id)
        {
            if saved
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id == request.id)
                && let Some(pending) = saved.pending.take()
            {
                pending.cancellation.cancel();
            }
            saved.result = Some(SuggestionResult::Dismissed);
            saved.save().await;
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
        if saved.turn_id != request.turn_id
            || !saved
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id == request.id)
        {
            return;
        }
        saved.pending = None;
        if request.cancellation.is_cancelled() {
            return;
        }
        if !request.manual
            && let Some(text) = &text
        {
            saved.result = Some(SuggestionResult::Ready(text.clone()));
            saved.save().await;
        }
        if let Some(view) = self.thread_views.get_mut(key) {
            view.chat_widget.apply_prompt_suggestion(request, text);
        }
    }
}
