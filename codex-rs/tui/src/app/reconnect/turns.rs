//! [ag] Ask the replacement daemon to check a working chat before restoring its view.

use super::*;

pub(in crate::app) type OpenChat = (ThreadId, Arc<Mutex<ThreadEventStore>>);

impl ThreadEventStore {
    fn recovery_turn(&self) -> Option<String> {
        codex_reconnect_policy::recovery_turn(
            self.active_turn_id(),
            self.pending_interrupt_turn_id.as_deref(),
            self.session
                .as_ref()
                .is_some_and(|session| session.read_only_history),
        )
        .map(str::to_owned)
    }
}

impl App {
    pub(in crate::app) fn open_daemon_chats(&self) -> Vec<OpenChat> {
        if !matches!(self.app_server_target, AppServerTarget::LocalDaemon { .. }) {
            return Vec::new();
        }
        let backend = self.selected_backend_id();
        self.threads
            .thread_event_channels
            .iter()
            .filter(|&(&id, channel)| {
                codex_reconnect_policy::Chat {
                    live: channel.attachment() == ThreadEventAttachment::Live,
                    archived: channel.archived,
                    owner: self.thread_backend_id(id),
                    parent_owned: self.agents().is_parent_owned(id),
                    temporary: self.threads.side_threads.get(&id).is_some_and(|side| {
                        side.storage == crate::app_server_session::SideChatStorage::Temporary
                    }),
                }
                .can_recover(backend)
            })
            .map(|(&id, channel)| (id, Arc::clone(&channel.store)))
            .collect()
    }

    pub(in crate::app) fn restart_turns(&self) -> Option<HashMap<ThreadId, String>> {
        let mut active = HashMap::new();
        for (id, store) in self.open_daemon_chats() {
            // Defer the CLI restart until the current notification finishes.
            if let Some(turn) = store.try_lock().ok()?.recovery_turn() {
                active.insert(id, turn);
            }
        }
        Some(active)
    }

    pub(in crate::app) async fn recover_background_chats(&mut self, server: &mut AppServerSession) {
        // The displayed conversation and restored sides have already consumed their IDs.
        let remaining: Vec<_> = server.fork.recovery_turns.keys().copied().collect();
        for id in remaining {
            if Some(id) != self.current_displayed_thread_id()
                && !matches!(
                    self.attach_live_thread_for_selection(server, id).await,
                    Ok(true)
                )
            {
                tracing::warn!(%id, "Could not reattach an active background conversation");
                let label = self.thread_label(id);
                self.chat_widget.add_error_message(format!(
                    "Codex could not verify whether {label} resumed. Open the conversation to check its last operation."
                ));
            }
            server.fork.recovery_turns.remove(&id);
        }
    }
}

pub(super) async fn working_turns(chats: Vec<OpenChat>) -> HashMap<ThreadId, String> {
    let mut active = HashMap::new();
    for (id, store) in chats {
        if let Some(turn) = store.lock().await.recovery_turn() {
            active.insert(id, turn);
        }
    }
    active
}
