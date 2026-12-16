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
    result: SuggestionResult,
    #[serde(skip)]
    path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
enum SuggestionResult {
    #[serde(skip)]
    Pending(SuggestionRequest),
    Ready(String),
    Dismissed,
}

// BackendId changes on restart. Local daemon and embedded clients share saved threads.
fn namespace(target: &AppServerTarget) -> String {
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
        if let SuggestionResult::Pending(request) = &self.result {
            request.cancellation.cancel();
        }
    }
}

impl TurnSuggestion {
    pub(super) fn pending_for(&self, turn_id: Option<&str>) -> Option<SuggestionRequest> {
        match &self.result {
            SuggestionResult::Pending(request)
                if self.turn_id.as_deref() == turn_id && !request.cancellation.is_cancelled() =>
            {
                Some(request.clone())
            }
            _ => None,
        }
    }

    async fn read(path: &Path) -> io::Result<Option<Self>> {
        match tokio::fs::read(path).await {
            Ok(bytes) => {
                let mut saved: Self = serde_json::from_slice(&bytes)?;
                if let SuggestionResult::Ready(text) = &saved.result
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
        if let Err(err) = self.write(path).await {
            tracing::warn!(%err, "could not save prompt suggestion for resume");
        }
    }

    async fn write(&self, path: PathBuf) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        tokio::task::spawn_blocking(move || -> io::Result<()> {
            let dir = path.parent().expect("suggestion cache directory");
            std::fs::create_dir_all(dir)?;
            let mut file = tempfile::NamedTempFile::new_in(dir)?;
            std::io::Write::write_all(&mut file, &bytes)?;
            file.persist(path)?;
            Ok(())
        })
        .await
        .map_err(io::Error::other)?
    }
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
            || !settings.tui.prompt_suggestions_enabled()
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
        if !self.threads.suggestions.contains_key(&key)
            && let Some(path) = &path
        {
            match TurnSuggestion::read(path).await {
                Ok(Some(saved)) => {
                    self.threads.suggestions.insert(key, saved);
                }
                Ok(None) => {}
                Err(err) => tracing::warn!(%err, "could not read saved prompt suggestion"),
            }
        }
        if let Some(saved) = self.threads.suggestions.get(&key)
            && saved.turn_id == request.turn_id
        {
            match &saved.result {
                SuggestionResult::Ready(text) => {
                    widget.apply_prompt_suggestion(request, Some(text.clone()));
                    return None;
                }
                SuggestionResult::Dismissed => {
                    widget.apply_prompt_suggestion(request, None);
                    return None;
                }
                SuggestionResult::Pending(pending) if !pending.cancellation.is_cancelled() => {
                    widget.attach_prompt_suggestion(pending.clone());
                    return None;
                }
                SuggestionResult::Pending(_) => {}
            }
        }
        self.threads.suggestions.insert(
            key,
            TurnSuggestion {
                turn_id: request.turn_id.clone(),
                result: SuggestionResult::Pending(request.clone()),
                path,
            },
        );
        Some(widget)
    }

    pub(in crate::app) async fn dismiss_prompt_suggestion(
        &mut self,
        backend: BackendId,
        request: &SuggestionRequest,
    ) {
        if let Some(saved) = self
            .threads
            .suggestions
            .get_mut(&backend.thread(request.thread_id))
            && saved.turn_id == request.turn_id
        {
            saved.result = SuggestionResult::Dismissed;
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
        let Some(saved) = self.threads.suggestions.get_mut(&key) else {
            return;
        };
        if request.cancellation.is_cancelled()
            || !matches!(&saved.result, SuggestionResult::Pending(pending) if pending.id == request.id)
        {
            return;
        }
        if let Some(text) = &text {
            saved.result = SuggestionResult::Ready(text.clone());
            saved.save().await;
        } else {
            self.threads.suggestions.remove(&key);
        }
        if let Some(view) = self.thread_views.get_mut(key) {
            view.chat_widget.apply_prompt_suggestion(request, text);
        }
    }
}
