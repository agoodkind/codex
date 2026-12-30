use super::*;
use crate::app_server_session::AppServerStartedThread;
use crate::continue_session::LaunchError;
use crate::continue_session::Request;

pub(super) enum Destination {
    InPlace(Option<String>),
    Separate,
}

impl App {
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
        // Keep the attachment for an in-place fallback until the launcher accepts the request.
        let launch = request.launch().await;
        if let Err(LaunchError::Rejected(reason)) = launch {
            return Destination::InPlace(Some(reason));
        }
        let result = match server.thread_unsubscribe(id).await {
            Err(error) => Err(format!("Cannot detach the saved session: {error}")),
            Ok(()) => request.confirm().await,
        };
        self.chat_widget.fork_in_progress = false;
        if let Err(reason) = result {
            let message = match launch {
                Err(LaunchError::Unconfirmed(error)) => error,
                _ => reason,
            };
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
