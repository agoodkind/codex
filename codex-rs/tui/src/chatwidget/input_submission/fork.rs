//! [ag] Connect message handoff decisions to the composer and app commands.

use super::*;
use crate::app_command::HandoffInput;
use crate::chatwidget::user_messages::UpdateRetry;
use codex_app_server_protocol::McpCommandResolveParams;
use codex_input_dispatch::submission;
use codex_input_dispatch::submission::Route;

impl submission::Submission for ChatWidget {
    fn is_agent_turn_running(&self) -> bool {
        ChatWidget::is_agent_turn_running(self)
    }

    fn is_running_or_admitted(&self) -> bool {
        self.turn_lifecycle.is_running_or_admitted()
    }

    fn handoff_turn_id(&self) -> Option<&str> {
        ChatWidget::handoff_turn_id(self)
    }
}

impl ChatWidget {
    pub(super) fn submission_route(
        &self,
        source: UserMessageSource,
        retry: Option<&UpdateRetry>,
    ) -> Result<Route, submission::MissingTurn> {
        let continuation = retry.and_then(|retry| retry.continuation.as_deref());
        submission::route(self, source.into(), continuation)
    }

    pub(super) fn restore_handoff(
        &mut self,
        message: UserMessage,
        record: &UserMessageHistoryRecord,
    ) -> (bool, Option<AppCommand>) {
        self.restore_user_message_to_composer(user_message_for_restore(message, record));
        (false, None)
    }

    /// Prepare explicit commands and images once, before recording the turn.
    pub(super) fn submission_preparation(
        &self,
        source: UserMessageSource,
        text: &str,
        bindings: &[MentionBinding],
        images: &[LocalImageAttachment],
    ) -> Option<Result<Vec<McpCommandResolveParams>, String>> {
        let requests = if matches!(
            source,
            UserMessageSource::Prompt
                | UserMessageSource::DirectEnter
                | UserMessageSource::StartupPrompt
        ) && let Some(thread_id) = self.thread_id
            && text.contains(':')
        {
            crate::mcp_commands::requests(
                &thread_id.to_string(),
                self.bottom_pane.mcp_commands(),
                text,
                bindings,
            )
        } else {
            Ok(Vec::new())
        };
        let prepare = (self.snapshot_local_images && !images.is_empty())
            || image_submission::needs_conversion(images)
            || !matches!(&requests, Ok(entries) if entries.is_empty());
        prepare.then_some(requests)
    }
}

pub(super) fn bind(command: &mut AppCommand, route: Route) {
    if let AppCommand::UserTurn { handoff, .. } = command {
        *handoff = match route {
            Route::Direct => None,
            Route::Queue => Some(HandoffInput::Queue),
            Route::Steer(turn) => Some(HandoffInput::Steer(turn)),
        };
    }
}
