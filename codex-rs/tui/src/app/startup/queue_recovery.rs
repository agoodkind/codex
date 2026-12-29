//! [ag] Reconcile only the local queue the user can currently edit.
//!
//! A thread change or disconnect drops the worker. A late reply must never
//! submit a message after the user has removed or edited it.

use super::App;
use super::AppServerSession;
use super::AppServerTarget;
use crate::app_server_session::LocalUpdateReceipts;
use crate::reactive::Task;
use codex_protocol::ThreadId;
use std::time::Duration;

#[derive(PartialEq)]
struct Pending {
    thread: ThreadId,
    messages: Vec<(String, Option<String>)>,
    running: bool,
}

impl Pending {
    fn current(app: &App, server: &AppServerSession) -> Option<Self> {
        if !matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. })
            || app.reconnect.offline
            || app.selected_backend_id() != server.backend_id()
            || app.chat_widget.is_read_only_view()
            || app.chat_widget.daemon_updating()
            || app.chat_widget.server_retiring()
        {
            return None;
        }
        let messages = app.chat_widget.local_update_pending();
        if messages.is_empty() {
            return None;
        }
        let thread = app.chat_widget.thread_id()?;
        if app.thread_unavailable(thread) {
            return None;
        }
        Some(Self {
            thread,
            messages,
            running: app.chat_widget.is_user_turn_pending_or_running(),
        })
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    pending: Option<Pending>,
    pub(super) task: Option<Task<LocalUpdateReceipts>>,
}

impl Recovery {
    pub(super) fn sync(&mut self, app: &App, server: &AppServerSession) {
        let pending = Pending::current(app, server);
        if pending == self.pending {
            return;
        }
        self.pending = pending;
        self.task = self.pending.as_ref().map(|pending| {
            let thread = pending.thread;
            let messages = pending.messages.clone();
            let mut reader = server.request_view();
            Task::spawn(async move {
                let mut delay = Duration::from_secs(1);
                loop {
                    let lookup = reader.local_update_receipts(thread, &messages);
                    match tokio::time::timeout(Duration::from_secs(30), lookup).await {
                        Ok(Ok(result))
                            if !result.retry_later
                                || !result.confirmed.is_empty()
                                || !result.missing.is_empty() =>
                        {
                            return result;
                        }
                        Ok(Ok(_)) => {}
                        Ok(Err(error)) => {
                            tracing::warn!(%thread, %error, "Could not check queued messages")
                        }
                        Err(_) => tracing::warn!(%thread, "Queued message check timed out"),
                    }
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(15));
                }
            })
        });
    }

    pub(super) fn finish(&mut self, app: &mut App, receipts: LocalUpdateReceipts) {
        // An unresolved legacy receipt remains editable. Check again only if
        // the queue, current thread or active turn changes.
        app.chat_widget.apply_local_update_receipts(receipts);
    }
}
