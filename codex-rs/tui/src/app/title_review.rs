//! [ag] Review generated titles after plans and every fifth completed turn.

use super::App;
use super::prompt_suggestions::Sample;
use super::prompt_suggestions::cache::namespace;
use super::prompt_suggestions::cache::write_cache;
use super::prompt_suggestions::sample_suggestion;
use super::thread_title::parse_thread_title;
use super::thread_views::ParkedView;
use crate::app_event::AppEvent;
use crate::app_event::ThreadTitleDestination;
use crate::app_server_session::AppServerSession;
use crate::app_server_session::AutomaticThreadName;
use crate::app_server_session::SideChatStorage;
use crate::backend_id::ThreadKey;
use crate::prompt_suggestions::SuggestionRequest;
use codex_app_server_client::AppServerRequestHandle;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::sync::OnceCell;
use tokio_util::sync::CancellationToken;

const REVIEW_INTERVAL: u64 = 5;

#[derive(Default, Serialize, Deserialize)]
struct Progress {
    generated_title: Option<String>,
    completed: u64,
    last_turn: Option<String>,
    #[serde(skip)]
    review_due: bool,
}

#[derive(Clone, Default)]
pub(super) struct TitleHistory {
    path: Option<PathBuf>,
    progress: Arc<OnceCell<Mutex<Progress>>>,
}

impl TitleHistory {
    async fn load(&self) -> Progress {
        if let Some(path) = &self.path {
            match tokio::fs::read(path).await {
                Ok(bytes) => match serde_json::from_slice(&bytes) {
                    Ok(progress) => return progress,
                    Err(error) => tracing::warn!(%error, "invalid thread title history"),
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => tracing::warn!(%error, "could not read thread title history"),
            }
        }
        Progress::default()
    }

    async fn progress(&self) -> tokio::sync::MutexGuard<'_, Progress> {
        self.progress
            .get_or_init(|| async { Mutex::new(self.load().await) })
            .await
            .lock()
            .await
    }

    async fn persist(&self, progress: &Progress) {
        if let Some(path) = &self.path
            && let Err(error) = write_cache(path.clone(), progress).await
        {
            tracing::warn!(%error, "could not save thread title history");
        }
    }

    pub(super) async fn saved(&self, generated_title: Option<String>) {
        let mut progress = self.progress().await;
        if generated_title.is_none() {
            progress.review_due = false;
        }
        progress.generated_title = generated_title;
        self.persist(&progress).await;
    }

    pub(super) async fn save_automatic(
        &self,
        writer: AutomaticThreadName,
        title: String,
        cancellation: &CancellationToken,
    ) {
        if writer.save(title.clone(), cancellation).await {
            self.saved(Some(title)).await;
        }
    }

    // A first-turn plan can finish before the initial title request.
    async fn checkpoint(
        &self,
        turn: Option<(String, bool)>,
        waiting_for_title: bool,
    ) -> Option<(String, String)> {
        let mut progress = match turn {
            Some(_) => self.progress().await,
            None => self.progress.get()?.lock().await,
        };
        if let Some((turn_id, proposed_plan)) = turn {
            if progress.last_turn.as_ref() == Some(&turn_id) {
                return None;
            }
            if progress.generated_title.is_none() && !waiting_for_title {
                return None;
            }
            progress.last_turn = Some(turn_id);
            progress.completed += 1;
            progress.review_due =
                proposed_plan || progress.completed.is_multiple_of(REVIEW_INTERVAL);
            self.persist(&progress).await;
        }
        if waiting_for_title || !std::mem::take(&mut progress.review_due) {
            return None;
        }
        Some((
            progress.last_turn.clone()?,
            progress.generated_title.clone()?,
        ))
    }
}

impl App {
    pub(super) fn title_history(&mut self, key: ThreadKey) -> TitleHistory {
        let view = self.thread_views.get(key);
        let target = match view.and_then(|view| view.parked.as_ref()) {
            Some(ParkedView::Root(root)) => root.target(),
            _ => &self.app_server_target,
        };
        let ephemeral = view.is_some_and(|view| view.chat_widget.config_ref().ephemeral)
            || self
                .threads
                .side_threads
                .get(&key.thread_id)
                .is_some_and(|side| side.storage == SideChatStorage::Temporary);
        let home = &self.local_settings.codex_home;
        self.threads
            .fork
            .title_history
            .entry(key)
            .or_insert_with(|| TitleHistory {
                path: (!ephemeral).then(|| {
                    home.as_path()
                        .join("thread-titles")
                        .join(namespace(target))
                        .join(format!("{}.json", key.thread_id))
                }),
                ..Default::default()
            })
            .clone()
    }

    pub(super) fn cancel_title_review(&mut self, id: ThreadId) {
        if let Some(cancel) = self
            .threads
            .pending_thread_titles
            .remove(&(id, ThreadTitleDestination::Review))
        {
            cancel.cancel();
        }
    }

    pub(super) async fn review_thread_title(
        &mut self,
        server: &mut AppServerSession,
        thread_id: ThreadId,
        turn: Option<(String, bool)>,
    ) {
        let backend_id = server.backend_id();
        let key = backend_id.thread(thread_id);
        let waiting = self
            .threads
            .pending_thread_titles
            .contains_key(&(thread_id, ThreadTitleDestination::Automatic));
        let deferred = turn.is_none();
        let history = self.title_history(key);
        let Some((turn_id, title)) = history.checkpoint(turn, waiting).await else {
            return;
        };
        if self.threads.renames.contains_key(&key)
            || self
                .threads
                .pending_thread_titles
                .keys()
                .any(|(id, _)| *id == thread_id)
        {
            return;
        }
        let Some(view) = self.thread_views.get(key) else {
            return;
        };
        let widget = &view.chat_widget;
        if (!deferred && widget.thread_name().as_ref() != Some(&title))
            || !widget.background_model_available()
            || widget.is_read_only_view()
        {
            return;
        }
        let handle = server.request_handle();
        let provider = widget.local_settings.tui.background.provider.clone();
        if provider.is_some() && matches!(handle, AppServerRequestHandle::Cloud(_)) {
            tracing::warn!("Configured background providers require a local or remote app server.");
            return;
        }
        let model = Sample::Review(&title).model(widget);
        let usage = widget.fork.background_usage.clone();
        let destination = ThreadTitleDestination::Review;
        let cancellation = CancellationToken::new();
        self.threads
            .pending_thread_titles
            .insert((thread_id, destination), cancellation.clone());
        let events = self.backend_completion_sender(backend_id);
        let writer = server.automatic_thread_name_writer(thread_id, Some(title.clone()));
        tokio::spawn(async move {
            let request = SuggestionRequest::for_title(
                thread_id,
                Some(turn_id.clone()),
                uuid::Uuid::new_v4(),
                &cancellation,
            );
            let result = sample_suggestion(
                &handle,
                &request,
                &turn_id,
                Sample::Review(&title),
                model,
                provider,
                usage,
            )
            .await;
            if let Some(updated) = result.as_deref().and_then(parse_thread_title)
                && updated != title
            {
                history.save_automatic(writer, updated, &cancellation).await;
            }
            events.send(AppEvent::GeneratedThreadTitle {
                backend_id,
                cancellation,
                thread_id,
                temporary_thread_id: None,
                destination,
                result: result.ok_or_else(|| "Could not review the current title.".to_string()),
            });
        });
    }
}

#[cfg(test)]
#[path = "title_review_tests.rs"]
mod tests;
