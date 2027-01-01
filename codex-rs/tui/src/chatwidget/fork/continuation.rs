use super::*;
use codex_side_chat_policy::Continuation;

#[derive(Default)]
pub(super) struct State {
    pending: Option<Pending>,
    startup: codex_side_chat_policy::Startup,
}

struct Pending {
    source: ThreadId,
    title: Option<String>,
}

impl ChatWidget {
    pub(in crate::chatwidget) fn continue_side_chat(&mut self, title: Option<String>) {
        if !self.side_conversation_active() {
            return;
        }
        if self.fork.continuation.pending.take().is_some() {
            self.add_info_message("Canceled /continue. The side chat stays open.".into(), None);
            return;
        }
        let Some(source) = self.thread_id() else {
            self.add_error_message("Wait for the side chat to open before using /continue.".into());
            return;
        };
        self.fork.continuation.pending = Some(Pending { source, title });
        self.dispatch_ready_continuation();
        self.request_redraw();
    }

    pub(in crate::chatwidget) fn continuation_notice(
        &self,
    ) -> Option<ratatui::widgets::Paragraph<'static>> {
        let request = self.fork.continuation.pending.as_ref()?;
        if !self.side_conversation_active() || self.thread_id() != Some(request.source) {
            return None;
        }
        Some(
            ratatui::widgets::Paragraph::new(ratatui::text::Line::from(vec![
                "• Waiting for the reply and queued messages before opening the saved session. "
                    .into(),
                "Enter /continue again to cancel the wait.".dim(),
            ]))
            .wrap(ratatui::widgets::Wrap { trim: true }),
        )
    }

    pub(in crate::chatwidget) fn tick_continuation(&mut self) {
        if !self.fork.continuation.startup.acknowledged()
            && let Some(id) = self.fork.continuation.startup.acknowledge(
                self.thread_id(),
                self.is_session_configured(),
                self.is_read_only_view(),
                self.blocks_direct_input,
                self.thread_stream_disconnected,
                self.daemon_updating(),
            )
        {
            crate::continue_session::acknowledge(self.config.codex_home.as_path(), id);
        }
        self.dispatch_ready_continuation();
    }

    fn dispatch_ready_continuation(&mut self) {
        let Some(request) = self.fork.continuation.pending.as_ref() else {
            return;
        };
        let status = Continuation::check(
            request.source,
            self.thread_id(),
            self.side_conversation_active(),
            || {
                self.is_user_turn_pending_or_running()
                    || self.has_pending_submission()
                    || self.has_unsent_input()
                    || self.input_queue.has_unconfirmed_messages()
                    || self.fork_in_progress
                    || self.daemon_updating()
                    || self.thread_stream_disconnected
                    || !self.app_event_tx.view_focused()
                    || self.has_active_modal()
            },
        );
        match status {
            Continuation::Stale => {
                self.fork.continuation.pending = None;
                return;
            }
            Continuation::Busy => return,
            Continuation::Ready => {}
        }
        if let Some(request) = self.fork.continuation.pending.take() {
            self.app_event_tx.send(AppEvent::ContinueSideChat {
                source: request.source,
                name: request.title,
            });
        }
    }
}
