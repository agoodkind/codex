// [ag] A conversation keeps its latest suggestion even when Codex replaces the composer.
use super::SuggestionRequest;
use crate::app::App;
use crate::app::background_storage;
use crate::app::resume_preparation::BackendSettings;
use crate::backend_id::BackendId;
use crate::chatwidget::ChatWidget;
use codex_prompt_suggestions::Finish;
use codex_prompt_suggestions::Start;
pub(in crate::app) use codex_prompt_suggestions::TurnSuggestion;
use codex_prompt_suggestions::background::Initialization;
use codex_prompt_suggestions::background::Request;
use std::io;
use std::path::Path;

async fn read(path: &Path) -> io::Result<Option<TurnSuggestion>> {
    background_storage::read(path)
        .await?
        .map(|bytes| TurnSuggestion::decode(path, &bytes))
        .transpose()
}

async fn save(saved: &TurnSuggestion) {
    let Some(path) = saved.path() else {
        return;
    };
    if let Err(err) = write_saved_suggestion(path, saved).await {
        tracing::warn!(%err, "could not save prompt suggestion for resume");
    }
}

async fn write_saved_suggestion(path: &Path, value: &TurnSuggestion) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    background_storage::write_async(path.to_owned(), bytes).await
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
        let Some(cache) = policy.cache(self.threads.fork.suggestions.contains_key(&key), || {
            widget.take_stash_refresh()
        }) else {
            request.cancellation.cancel();
            return None;
        };
        let path = cache.persistent.then(|| {
            background_storage::path(
                settings.codex_home.as_path(),
                "prompt-suggestions",
                target,
                request.thread_id,
            )
        });
        match cache.initialization {
            Initialization::Refresh => {
                self.threads
                    .fork
                    .suggestions
                    .insert(key, TurnSuggestion::new(request, path.clone()));
            }
            Initialization::Load => {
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
            Initialization::Reuse => {}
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
