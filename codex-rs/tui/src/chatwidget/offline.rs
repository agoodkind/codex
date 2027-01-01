//! Allow local navigation and editing while the server verifies the active workspace.

use super::ChatWidget;
use super::RestartInput;
use crate::app_event::AppEvent;
use crate::app_server_session::AppServerSession;
use crate::bottom_pane::ComposerDraftSnapshot;
use crate::chatwidget::user_messages::MessageDelivery;
use crate::startup_draft::workspace_retry::WorkspaceCheck;
use crate::startup_draft::workspace_retry::WorkspaceStatus;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::ThreadItemPayload;
use codex_app_server_protocol::ThreadReadParams;
use codex_app_server_protocol::ThreadReadResponse;
use codex_protocol::ThreadId;
use std::io;
use std::path::PathBuf;
use tokio::sync::watch;
use uuid::Uuid;

type Store = codex_offline_input::Store<RestartInput>;
type Verification = watch::Receiver<WorkspaceCheck>;

#[derive(Default)]
pub(super) struct Offline {
    status: Option<WorkspaceStatus>,
    thread: Option<ThreadId>,
    path: Option<PathBuf>,
    store: Option<Store>,
    last_draft: Option<ComposerDraftSnapshot>,
    dirty: bool,
    persisted: bool,
    failed: bool,
}

impl Offline {
    pub(super) fn message_id(&self) -> String {
        let id = Uuid::new_v4();
        if self.store.is_some() {
            format!("offline-{id}")
        } else {
            id.to_string()
        }
    }

    pub(super) fn queue_changed(&mut self) {
        self.dirty = true;
    }
}

pub(crate) async fn changed(waiting: Option<Verification>) {
    if let Some(mut receiver) = waiting {
        let _ = receiver.changed().await;
    } else {
        std::future::pending().await
    }
}

impl ChatWidget {
    pub(crate) fn workspace_pending(&self) -> bool {
        let local = &self.fork.offline;
        local.failed
            || matches!(
                local.status,
                Some(WorkspaceStatus::Waiting | WorkspaceStatus::Failed(_))
            )
    }

    #[cfg(test)]
    pub(crate) fn set_workspace_pending_for_test(&mut self, pending: bool) {
        self.fork.offline.status = pending.then_some(WorkspaceStatus::Waiting);
    }

    pub(crate) fn begin_workspace_check(&mut self, server: &mut AppServerSession) {
        if let Some(check) = server.workspace_check() {
            server.adopt_verified_workspace(&check.borrow());
            self.show_workspace_status(check.borrow().status.clone());
        }
    }

    fn show_workspace_status(&mut self, status: WorkspaceStatus) {
        if self.fork.offline.status.as_ref() == Some(&status) {
            return;
        }
        let was_waiting = self.workspace_pending();
        self.fork.offline.status = Some(status.clone());
        match status {
            WorkspaceStatus::Waiting => {
                self.set_footer_hint_override(Some(vec![(
                    "Waiting for network".into(),
                    String::new(),
                )]));
            }
            WorkspaceStatus::Failed(reason) => {
                self.set_footer_hint_override(None);
                self.add_error_message(format!("Codex could not verify the workspace: {reason}. Reopen the chat after resolving the error."));
            }
            WorkspaceStatus::Ready => {
                if was_waiting {
                    self.set_footer_hint_override(None);
                    if self.refresh_config_panel(None) {
                        self.app_event_tx
                            .send(AppEvent::RefreshConfigReasoningSummary);
                    }
                }
            }
        }
        self.refresh_queue_hints();
        self.request_redraw();
    }

    pub(crate) async fn sync_workspace(
        &mut self,
        server: &mut AppServerSession,
    ) -> Option<Verification> {
        let mut receiver = server.workspace_check()?;
        let mut check = receiver.borrow_and_update().clone();
        if check.status == WorkspaceStatus::Waiting && receiver.has_changed().is_err() {
            check = receiver.borrow().clone();
            if check.status == WorkspaceStatus::Waiting {
                check.status = WorkspaceStatus::Failed("Reopen the chat to reconnect.".into());
            }
        }
        let wait = (check.status == WorkspaceStatus::Waiting).then_some(receiver);
        let ready = check.status == WorkspaceStatus::Ready;
        let became_ready =
            ready && self.fork.offline.status.as_ref() != Some(&WorkspaceStatus::Ready);
        if became_ready {
            server.adopt_verified_workspace(&check);
        }
        self.show_workspace_status(check.status.clone());
        if self.queues_locally() {
            if became_ready {
                self.maybe_send_next_queued_input();
            }
            return wait;
        }
        let Some(thread) = self.thread_id() else {
            return wait;
        };
        if self.read_only_history || self.blocks_direct_input {
            return wait;
        }
        let opening = self.fork.offline.thread != Some(thread);
        if opening {
            let path = codex_offline_input::path(
                self.local_settings.codex_home.as_path(),
                &check.user,
                &check.workspace,
                thread,
            );
            self.fork.offline = Offline {
                status: Some(check.status),
                thread: Some(thread),
                path: Some(path.clone()),
                dirty: true,
                ..Default::default()
            };
            if let Err(error) = self.restore_offline_input(server, thread, path).await {
                self.offline_storage_error(error);
                return wait;
            }
        }
        if self.fork.offline.failed {
            return wait;
        }
        if codex_offline_input::should_write(ready, self.fork.offline.store.is_some(), became_ready)
            && let Err(error) = self.save_offline_input(server, thread).await
        {
            self.offline_storage_error(error);
            return wait;
        }
        if ready && (became_ready || opening) {
            self.maybe_send_next_queued_input();
        }
        wait
    }

    async fn restore_offline_input(
        &mut self,
        server: &mut AppServerSession,
        thread: ThreadId,
        path: PathBuf,
    ) -> io::Result<()> {
        if !path.try_exists()? {
            return Ok(());
        }
        let store = match Store::open(path) {
            Ok(store) => store,
            // Another pane will submit the saved queue. This pane can still read the chat.
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(error) => return Err(error),
        };
        if let Some(mut input) = store.input().cloned() {
            if input.state.has_unconfirmed_messages() {
                let history = server
                    .thread_read(thread, true)
                    .await
                    .map_err(|error| io::Error::other(error.to_string()))?;
                let confirmed = history
                    .turns
                    .iter()
                    .flat_map(codex_app_server_protocol::Turn::item_payloads)
                    .filter_map(|item| match item {
                        ThreadItemPayload::UserMessage { client_id, .. } => client_id.clone(),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                input.state.reconcile_confirmed_messages(&confirmed);
            }
            // A parked view or CLI restart can already have restored this input.
            if codex_offline_input::can_restore(
                self.input_queue.queued_user_messages.is_empty(),
                self.composer_is_empty(),
                !input.state.queued_user_messages.is_empty(),
            ) {
                self.restore_restart_input(input)?;
            }
        }
        self.fork.offline.store = Some(store);
        Ok(())
    }

    async fn save_offline_input(
        &mut self,
        server: &AppServerSession,
        thread: ThreadId,
    ) -> io::Result<()> {
        let state = codex_offline_input::SaveState {
            preparing_images: self.pending_image_submission.is_some(),
            submitting: self.has_pending_submission(),
            configured: self.is_session_configured(),
        };
        if !state.ready() {
            return Ok(());
        }
        let draft = self.bottom_pane.composer_recovery_snapshot();
        let queued = !self.input_queue.queued_user_messages.is_empty();
        let local = &mut self.fork.offline;
        if !local.dirty && local.last_draft.as_ref() == Some(&draft) {
            return Ok(());
        }
        local.dirty = false;
        local.last_draft = Some(draft.clone());
        if !queued
            && draft.text.is_empty()
            && draft.local_images.is_empty()
            && draft.remote_image_urls.is_empty()
            && draft.pending_pastes.is_empty()
        {
            if let Some(store) = local.store.as_mut() {
                store.clear()?;
                local.store = None;
            }
            return Ok(());
        }
        if local.store.is_none() {
            let path = local
                .path
                .clone()
                .ok_or_else(|| io::Error::other("Missing offline input path"))?;
            let store = Store::open(path)?;
            if store.input().is_some() {
                return Err(io::Error::other(
                    "Reopen this chat to restore its pending messages.",
                ));
            }
            local.store = Some(store);
        }
        let mut state = self
            .capture_thread_input_state()
            .ok_or_else(|| io::Error::other("Cannot capture offline messages"))?;
        state.composer = None;
        state.restart_forms.clear();
        state.questions = None;
        state.pending_steers.clear();
        state.user_turn_pending_start = false;
        state.safety_buffering_prompt = None;
        let input = self
            .snapshot_for_restart(state, Some(draft), Vec::new())?
            .ok_or_else(|| io::Error::other("Cannot preserve the pending attachments"))?;
        let local = &mut self.fork.offline;
        local
            .store
            .as_mut()
            .ok_or_else(|| io::Error::other("Missing offline input store"))?
            .save(input)?;
        if queued && !local.persisted {
            let handle = server.request_handle();
            handle
                .request_typed::<ThreadReadResponse>(ClientRequest::ThreadRead {
                    request_id: RequestId::String(format!("offline-save-{}", Uuid::new_v4())),
                    params: ThreadReadParams {
                        thread_id: thread.to_string(),
                        include_turns: false,
                    },
                })
                .await
                .map_err(io::Error::other)?;
            local.persisted = true;
        }
        Ok(())
    }

    // Record the receipt before submitting. A restart must reconcile an uncertain send.
    pub(super) fn record_offline_dispatch(&mut self, client_id: &str) -> io::Result<()> {
        if let Some(store) = self.fork.offline.store.as_mut()
            && let Some(mut input) = store.input().cloned()
            && let Some(message) = input.state.queued_user_messages.front_mut()
            && message.delivery == MessageDelivery::Unsent
        {
            message.delivery = MessageDelivery::Unconfirmed(Some(client_id.to_owned()));
            store.save(input)?;
        }
        Ok(())
    }

    pub(super) fn offline_storage_error(&mut self, error: io::Error) {
        self.fork.offline.failed = true;
        self.add_error_message(format!(
            "Codex paused sending. Could not save or restore local input: {error}"
        ));
    }
}

#[cfg(test)]
mod tests;
