use super::*;
use crate::app_server_session::AppServerStartedThread;
use crate::continue_session::Request;
use codex_side_chat_policy::Continuation;
use codex_side_chat_policy::Handoff;

pub(super) enum Destination {
    InPlace(Option<String>),
    Separate,
}

impl App {
    pub(super) fn prepare_continuation(&mut self, event: &mut AppEvent) -> bool {
        let AppEvent::ContinueSideChat { source, name } = event else {
            return true;
        };
        let status = Continuation::check(
            *source,
            self.current_displayed_thread_id(),
            self.chat_widget.side_conversation_active(),
            || {
                self.chat_widget.is_user_turn_pending_or_running()
                    || self.chat_widget.has_unsent_input()
            },
        );
        match status {
            Continuation::Stale => false,
            Continuation::Busy => {
                self.chat_widget.add_info_message(
                    "Side chat input changed. Enter /continue again when ready.".into(),
                    None,
                );
                false
            }
            Continuation::Ready => {
                *event = AppEvent::ForkCurrentSession { name: name.take() };
                true
            }
        }
    }

    pub(super) async fn continue_in_terminal(
        &mut self,
        tui: &mut tui::Tui,
        server: &mut AppServerSession,
        source: ThreadId,
        fork: &AppServerStartedThread,
    ) -> Destination {
        if server.uses_remote_workspace() {
            return Destination::InPlace(None);
        }
        let id = fork.session.thread_id;
        let mut request = match Request::prepare(
            self.config.codex_home.as_path(),
            &fork.session.cwd.to_path_buf(),
            id,
            server.uses_embedded_app_server(),
        ) {
            Ok(Some(request)) => request,
            Ok(None) => return Destination::InPlace(None),
            Err(error) => return Destination::InPlace(Some(error)),
        };
        let handoff = match Handoff::after_launch(request.launch().await) {
            Ok(handoff) => handoff,
            Err(reason) => return Destination::InPlace(Some(reason)),
        };
        let result = match server.thread_unsubscribe(id).await {
            Err(error) => Err(format!("Cannot detach the saved session: {error}")),
            Ok(()) => request.confirm().await,
        };
        self.chat_widget.fork_in_progress = false;
        if let Err(message) = handoff.finish(result) {
            self.chat_widget.add_error_message(format!(
                "{message} To open it manually, run codex resume {id}."
            ));
        } else if let Err(error) = self.return_from_continuation(tui, server, source).await {
            self.chat_widget.add_error_message(format!(
                "The saved session opened, but Codex could not return to the parent chat: {error}"
            ));
        }
        Destination::Separate
    }

    async fn return_from_continuation(
        &mut self,
        tui: &mut tui::Tui,
        server: &mut AppServerSession,
        source: ThreadId,
    ) -> Result<()> {
        let Some(side) = self.threads.side_threads.get(&source) else {
            return Ok(());
        };
        let parent = side.parent_thread_id;
        self.select_agent_thread(tui, server, parent).await?;
        if self.current_displayed_thread_id() == Some(parent) {
            sidebar_close::execute(self, tui, server, source, sidebar_close::Action::CloseTab)
                .await?;
            self.focus_returned_parent_composer(parent).await?;
        }
        Ok(())
    }
}
