//! [ag] Read the current queue without removing a message before dispatch.

use super::*;
use crate::chatwidget::image_submission::PendingImageSubmission;
use crate::chatwidget::user_messages::UpdateRetry;
use codex_input_dispatch::Action;
use codex_input_dispatch::Source;
use codex_input_dispatch::Transfer;

impl From<UserMessageSource> for Source {
    fn from(source: UserMessageSource) -> Self {
        match source {
            UserMessageSource::StartupPrompt => Self::StartupPrompt,
            UserMessageSource::Prompt => Self::Prompt,
            UserMessageSource::InlinePlan => Self::InlinePlan,
            UserMessageSource::DirectEnter => Self::DirectEnter,
            UserMessageSource::QuestionAnswer => Self::QuestionAnswer,
            UserMessageSource::SafetyRecourse => Self::SafetyRecourse,
        }
    }
}

impl<'a> From<&'a QueuedUserMessage> for Action<'a> {
    fn from(entry: &'a QueuedUserMessage) -> Self {
        match entry.action {
            QueuedInputAction::Plain => Self::Plain(&entry.user_message.text),
            QueuedInputAction::Literal => Self::Literal,
            QueuedInputAction::ParseSlash | QueuedInputAction::PersistentCommand => Self::Command,
            QueuedInputAction::RunShell => Self::Shell,
        }
    }
}

impl codex_input_dispatch::Backend for ChatWidget {
    fn server_retiring(&self) -> bool {
        ChatWidget::server_retiring(self)
    }

    fn daemon_updating(&self) -> bool {
        ChatWidget::daemon_updating(self)
    }

    fn queues_locally(&self) -> bool {
        ChatWidget::queues_locally(self)
    }

    fn workspace_pending(&self) -> bool {
        ChatWidget::workspace_pending(self)
    }

    fn is_user_turn_pending_or_running(&self) -> bool {
        ChatWidget::is_user_turn_pending_or_running(self)
    }
}

impl codex_input_dispatch::Queue for ChatWidget {
    fn generating_title(&self) -> bool {
        self.bottom_pane.is_generating_title()
    }

    fn only_user_shell_commands_running(&self) -> bool {
        ChatWidget::only_user_shell_commands_running(self)
    }

    fn can_retry_update_steer(&self) -> bool {
        ChatWidget::can_retry_update_steer(self)
    }

    fn transfer(&self) -> Option<Transfer<'_>> {
        let entry = self.input_queue.queued_user_messages.front()?;
        Some(Transfer {
            source: entry.source.into(),
            unsent: entry.delivery == MessageDelivery::Unsent,
            action: entry.into(),
            preparing_images: self.pending_image_submission.is_some(),
            pending_start: self.input_queue.user_turn_pending_start,
            rejected_steers: !self.input_queue.rejected_steers_queue.is_empty(),
        })
    }
}

impl ChatWidget {
    pub(super) fn current_turn_has_committed_user_input(&self) -> bool {
        self.last_turn_id().is_some_and(|turn_id| {
            self.turn_lifecycle
                .fork
                .last_committed_user_input_turn_id
                .as_deref()
                == Some(turn_id)
        })
    }

    pub(super) fn submit_composer_message(&mut self, message: UserMessage) {
        let preparing = self.pending_image_submission.is_some();
        let accepted = self.submit_prompt(message, UserMessageSource::DirectEnter);
        self.finish_composer_send(accepted, preparing);
    }

    pub(super) fn queue_composer_message(&mut self, message: UserMessage) {
        self.queue_composer_input(message, QueuedInputAction::Plain, Vec::new());
    }

    pub(super) fn queue_composer_input(
        &mut self,
        message: UserMessage,
        action: QueuedInputAction,
        pastes: Vec<(String, String)>,
    ) -> bool {
        let preparing = self.pending_image_submission.is_some();
        let accepted = self.queue_user_message_with_options(message, action, pastes);
        if matches!(
            action,
            QueuedInputAction::Plain | QueuedInputAction::Literal
        ) {
            self.finish_composer_send(accepted, preparing);
        }
        accepted
    }

    // Only a new composer submission can consume the stash. Draining a queue cannot.
    fn finish_composer_send(&mut self, accepted: bool, preparing: bool) {
        use codex_input_dispatch::submission::StashAfterSend;

        match codex_input_dispatch::submission::stash_after_send(
            accepted,
            self.bottom_pane.has_stashed_draft(),
            preparing,
            self.pending_image_submission.is_some(),
        ) {
            StashAfterSend::Keep => {}
            StashAfterSend::WaitForImages => {
                if let Some(pending) = self.pending_image_submission.as_mut() {
                    pending.restore_stash = true;
                }
            }
            StashAfterSend::Restore => self.bottom_pane.restore_stash_after_send(),
        }
    }

    pub(super) fn clear_suggestion_on_input(&mut self, input: &InputResult) {
        // Commands such as /side can switch views without starting a new turn.
        if matches!(
            input,
            InputResult::Submitted { .. } | InputResult::Queued { .. }
        ) {
            self.clear_prompt_suggestion();
        }
    }
}

/// A recovered prompt already passed slash and shell command parsing.
pub(super) fn prepare_retry(message: &mut QueuedUserMessage) -> Option<UpdateRetry> {
    let MessageDelivery::VerifiedMissing(retry) = &message.delivery else {
        return None;
    };
    message.action = QueuedInputAction::Literal;
    Some(retry.clone())
}

pub(super) fn preview(pending: &PendingImageSubmission) -> String {
    if pending.has_commands {
        format!("Loading MCP instructions: {}", pending.message.text)
    } else {
        format!("Preparing images: {}", pending.message.text)
    }
}
