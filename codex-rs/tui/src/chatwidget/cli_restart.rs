//! [ag] Restart a local CLI with its draft and unsent commands. The server
//! keeps the running turn and any messages it already accepted.

use super::ChatWidget;
use super::user_messages::MessageDelivery;
use super::user_messages::ThreadInputState;
use super::user_messages::UserMessageHistoryRecord;
use super::user_messages::UserMessageSource;
use crate::bottom_pane::ComposerDraftSnapshot;
use crate::clipboard_paste::PastedImages;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codex_app_server_protocol::UserInput;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;

// JSON null alone cannot distinguish an explicit reset from an omitted setting.
pub(super) mod collaboration_mask {
    use codex_protocol::config_types::CollaborationModeMask;
    use serde::Deserialize;
    use serde::Deserializer;
    use serde::Serialize;
    use serde::Serializer;

    pub(crate) fn serialize<S: Serializer>(
        mask: &Option<CollaborationModeMask>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        mask.as_ref()
            .map(|mask| {
                (
                    mask,
                    mask.reasoning_effort == Some(None),
                    mask.developer_instructions == Some(None),
                )
            })
            .serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<CollaborationModeMask>, D::Error> {
        let saved = Option::<(CollaborationModeMask, bool, bool)>::deserialize(deserializer)?;
        Ok(saved.map(|(mut mask, reset_effort, reset_instructions)| {
            if reset_effort {
                mask.reasoning_effort = Some(None);
            }
            if reset_instructions {
                mask.developer_instructions = Some(None);
            }
            mask
        }))
    }
}

// Base64 needs four bytes for each three input bytes. The restart writer
// checks the total size again after including the draft and queue.
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024 / 4 * 3;

#[derive(Clone, Serialize, Deserialize)]
struct RestartImage {
    filename: OsString,
    data: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RestartInput {
    draft: Option<ComposerDraftSnapshot>,
    pub(crate) state: ThreadInputState,
    images: HashMap<PathBuf, RestartImage>,
    #[serde(default)]
    forms: Vec<crate::bottom_pane::RestartForm>,
}

impl RestartInput {
    // One clipboard image may occur in both the draft and a recall entry.
    fn visit_paths(&mut self, mut visit: impl FnMut(&mut PathBuf)) {
        if let Some(draft) = &mut self.draft {
            for image in &mut draft.local_images {
                visit(&mut image.path);
            }
            for entry in &mut draft.startup_local_history {
                for path in &mut entry.local_image_paths {
                    visit(path);
                }
            }
        }
        if let Some(composer) = &mut self.state.composer {
            for image in &mut composer.local_images {
                visit(&mut image.path);
            }
        }
        for message in &mut self.state.queued_user_messages {
            for image in &mut message.user_message.local_images {
                visit(&mut image.path);
            }
            if let Some(items) = &mut message.prepared_images {
                for item in items {
                    if let UserInput::LocalImage { path, .. } = item {
                        visit(path);
                    }
                }
            }
        }
        for message in self
            .state
            .rejected_steers_queue
            .iter_mut()
            .chain(self.state.safety_buffering_prompt.iter_mut())
            .chain(self.state.initial_user_message.iter_mut())
        {
            for image in &mut message.local_images {
                visit(&mut image.path);
            }
        }
    }

    fn capture_images(&mut self, registry: &PastedImages) -> io::Result<bool> {
        let mut paths = HashSet::new();
        self.visit_paths(|path| {
            paths.insert(path.clone());
        });
        let mut remaining = MAX_IMAGE_BYTES;
        for path in paths {
            let Some(filename) = registry.restart_filename(&path) else {
                continue;
            };
            let file = File::open(&path)?;
            let size = file.metadata()?.len();
            if size > remaining {
                return Ok(false);
            }
            let mut bytes = Vec::new();
            file.take(size + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 != size {
                return Err(io::Error::other("A pasted image changed during restart"));
            }
            remaining -= size;
            self.images.insert(
                path,
                RestartImage {
                    filename,
                    data: STANDARD.encode(bytes),
                },
            );
        }
        Ok(true)
    }

    fn restore_images(&mut self, registry: &PastedImages) -> io::Result<()> {
        let staged = PastedImages::default();
        let mut replacements = HashMap::new();
        for (path, image) in self.images.drain() {
            let bytes = STANDARD.decode(image.data).map_err(io::Error::other)?;
            let copy = staged.copy(bytes.as_slice(), Path::new(&image.filename))?;
            replacements.insert(path, copy);
        }
        self.visit_paths(|path| {
            if let Some(copy) = replacements.get(path) {
                path.clone_from(copy);
            }
        });
        registry.adopt_restart_images(staged);
        Ok(())
    }
}

impl ChatWidget {
    // Check before taking a thread snapshot, which cancels image preparation.
    pub(crate) fn can_capture_parked_input(&self) -> bool {
        self.can_capture_restart_input() && self.bottom_pane.restart_forms().is_empty()
    }

    pub(crate) fn can_capture_restart_input(&self) -> bool {
        let queue = &self.input_queue;
        self.bottom_pane.can_restart_with_draft()
            && !self.interrupts.has_pending_form()
            && self.can_restart_after_voice()
            && !self.permission_popup_pending
            && self.initial_user_message.is_none()
            && self.pending_image_submission.is_none()
            && self.pending_image_paste.is_none()
            && self.pending_clipboard.is_none()
            && !self.fork_in_progress
            && !self.thread_stream_disconnected
            && self.dot_retry_draft.is_none()
            && !self.has_pending_submission()
            && queue.pending_steers.is_empty()
            && queue.startup_submission.is_none()
            && !queue.submissions_paused()
            && !queue.rate_limit_recovery_pending
    }

    pub(crate) fn capture_restart_input(&mut self) -> io::Result<Option<RestartInput>> {
        if !self.can_capture_restart_input() {
            return Ok(None);
        }

        // Flush buffered keystrokes before recording the cursor and placeholder ranges.
        let draft = self.composer_draft_snapshot();
        let Some(mut state) = self.capture_thread_input_state() else {
            return Ok(None);
        };
        state.composer = None;
        state.safety_buffering_prompt = None;
        self.snapshot_for_restart(state, Some(draft))
    }

    pub(crate) fn snapshot_parked(
        &self,
        input: &ThreadInputState,
    ) -> io::Result<Option<RestartInput>> {
        self.snapshot_for_restart(input.clone(), None)
    }

    fn snapshot_for_restart(
        &self,
        mut state: ThreadInputState,
        draft: Option<ComposerDraftSnapshot>,
    ) -> io::Result<Option<RestartInput>> {
        if !state.pending_steers.is_empty()
            || state.user_turn_pending_start
            || state.submit_pending_steers_after_interrupt
            || state.startup_submission.is_some()
            || state
                .composer
                .as_ref()
                .is_some_and(|draft| draft.disconnected_command.is_some())
        {
            return Ok(None);
        }
        for message in &mut state.queued_user_messages {
            match &message.delivery {
                MessageDelivery::AwaitingAttachment(_) => return Ok(None),
                MessageDelivery::AwaitingDispatch(receipt) => {
                    let Some(decision) = receipt.get() else {
                        return Ok(None);
                    };
                    message.delivery = match decision {
                        Some(id) => MessageDelivery::Unconfirmed(Some(id.clone())),
                        None => {
                            state.recovered_queue = true;
                            MessageDelivery::Unsent
                        }
                    };
                }
                _ => {}
            }
        }
        let forms = if draft.is_some() {
            self.bottom_pane.restart_forms()
        } else {
            Vec::new()
        };
        let mut input = RestartInput {
            forms,
            draft,
            state,
            images: HashMap::new(),
        };
        if !input.capture_images(&self.app_event_tx.pasted_images)? {
            return Ok(None);
        }
        Ok(Some(input))
    }

    pub(crate) fn restore_parked(&self, mut input: RestartInput) -> io::Result<ThreadInputState> {
        if input.draft.is_some() {
            return Err(io::Error::other(
                "Cannot restore an active draft as a parked chat",
            ));
        }
        input.restore_images(&self.app_event_tx.pasted_images)?;
        Ok(input.state)
    }

    pub(crate) fn restore_restart_input(&mut self, mut input: RestartInput) -> io::Result<()> {
        input.restore_images(&self.app_event_tx.pasted_images)?;
        self.restore_cloud_switch_draft(
            input
                .draft
                .ok_or_else(|| io::Error::other("Missing active draft in CLI restart"))?,
        );
        self.bottom_pane.restore_restart_forms(input.forms);
        let mut saved = input.state;
        self.bottom_pane.restore_questions(saved.questions.take());
        if saved.status_surface_overrides != Default::default() {
            self.restore_status_surface_overrides(saved.status_surface_overrides);
        }
        // Reattachment may already have accepted more input. Older messages come first.
        let queue = &mut self.input_queue;
        saved.queued_user_message_history_records.resize(
            saved.queued_user_messages.len(),
            UserMessageHistoryRecord::UserMessageText,
        );
        saved.rejected_steer_history_records.resize(
            saved.rejected_steers_queue.len(),
            UserMessageHistoryRecord::UserMessageText,
        );
        saved
            .rejected_steer_sources
            .resize(saved.rejected_steers_queue.len(), UserMessageSource::Prompt);
        saved
            .queued_user_messages
            .append(&mut queue.queued_user_messages);
        saved
            .queued_user_message_history_records
            .append(&mut queue.queued_user_message_history_records);
        saved
            .rejected_steers_queue
            .append(&mut queue.rejected_steers_queue);
        saved
            .rejected_steer_sources
            .append(&mut queue.rejected_steer_sources);
        saved
            .rejected_steer_history_records
            .append(&mut queue.rejected_steer_history_records);
        queue.queued_user_messages = saved.queued_user_messages;
        queue.queued_user_message_history_records = saved.queued_user_message_history_records;
        queue.rejected_steers_queue = saved.rejected_steers_queue;
        queue.rejected_steer_sources = saved.rejected_steer_sources;
        queue.rejected_steer_history_records = saved.rejected_steer_history_records;
        queue.recovered_queue |= saved.recovered_queue;
        queue.recovered_answers |= saved.recovered_answers;
        self.refresh_pending_input_preview();
        self.request_redraw();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bottom_pane::QueuedInputAction;
    use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
    use crate::chatwidget::user_messages::QueuedUserMessage;
    use crate::chatwidget::user_messages::UserMessage;
    use codex_protocol::user_input::TextElement;
    use pretty_assertions::assert_eq;

    #[tokio::test]
    async fn ag_cli_restart_preserves_draft_and_recreates_pasted_images() -> io::Result<()> {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        let registry = chat.app_event_tx.pasted_images.clone();
        let source = registry.copy(&b"clipboard bytes"[..], Path::new("original.png"))?;
        let label = "[Image #1]";
        let cursor = "é ".len();
        let text = format!("é {label} draft");
        let element = TextElement::new((cursor..cursor + label.len()).into(), Some(label.into()));
        chat.bottom_pane.set_composer_text(
            text.clone(),
            vec![element.clone()],
            vec![source.clone()],
        );
        chat.bottom_pane.set_composer_cursor(cursor);
        chat.turn_lifecycle.agent_turn_running = true;
        let input = chat
            .capture_restart_input()?
            .expect("an active turn permits restart");
        let encoded = serde_json::to_vec(&input)?;
        registry.clear();
        assert!(!source.exists());

        let (mut resumed, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        resumed.restore_restart_input(serde_json::from_slice(&encoded)?)?;
        let draft = resumed.composer_draft_snapshot();
        assert_eq!(draft.text, text);
        assert_eq!(draft.cursor, cursor);
        assert_eq!(draft.text_elements, vec![element]);
        let restored = &draft.local_images[0].path;
        assert_eq!(std::fs::read(restored)?, b"clipboard bytes");
        assert_eq!(
            resumed
                .app_event_tx
                .pasted_images
                .filename(restored)
                .as_deref(),
            Some("original.png")
        );
        resumed.app_event_tx.pasted_images.clear();
        assert!(!restored.exists());
        Ok(())
    }

    #[tokio::test]
    async fn ag_cli_restart_keeps_command_order_and_unconfirmed_receipts() -> io::Result<()> {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.status_surface_overrides.status_line_use_colors = Some(false);
        let mut held = QueuedUserMessage::from(UserMessage::from("sent once"));
        held.delivery = MessageDelivery::Unconfirmed(Some("receipt".into()));
        chat.input_queue.queued_user_messages.extend([
            held,
            QueuedUserMessage::new(UserMessage::from("/status"), QueuedInputAction::ParseSlash),
            QueuedUserMessage::new(UserMessage::from("/status"), QueuedInputAction::Literal),
        ]);
        let input = chat.capture_restart_input()?.expect("capture the queue");
        let encoded = serde_json::to_vec(&input)?;
        let (mut resumed, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        resumed.restore_restart_input(serde_json::from_slice(&encoded)?)?;
        assert!(!resumed.maybe_send_next_queued_input());
        assert_eq!(
            resumed.status_surface_overrides,
            chat.status_surface_overrides
        );
        assert_eq!(
            resumed.input_queue.queued_user_messages,
            chat.input_queue.queued_user_messages
        );
        resumed.reconcile_recovered_messages(&["receipt".into()]);
        let queue = &resumed.input_queue.queued_user_messages;
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].action, QueuedInputAction::ParseSlash);
        assert_eq!(queue[1].action, QueuedInputAction::Literal);
        Ok(())
    }

    #[tokio::test]
    async fn ag_cli_restart_restores_a_parked_threads_draft_and_queue() -> io::Result<()> {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.apply_external_edit("parked draft".into());
        chat.input_queue
            .queued_user_messages
            .push_back(UserMessage::from("follow-up").into());
        let mut parked = chat
            .capture_thread_input_state()
            .expect("capture parked chat");
        let saved = chat.snapshot_parked(&parked)?.expect("safe parked chat");
        let encoded = serde_json::to_vec(&saved)?;
        let (resumed, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        let restored = resumed.restore_parked(serde_json::from_slice(&encoded)?)?;
        assert_eq!(
            restored.composer.as_ref().expect("draft").text,
            "parked draft"
        );
        assert_eq!(restored.queued_user_messages, parked.queued_user_messages);
        parked.user_turn_pending_start = true;
        assert!(chat.snapshot_parked(&parked)?.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn ag_cli_restart_defers_in_flight_work_and_oversized_pastes() -> io::Result<()> {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.input_queue.user_turn_pending_start = true;
        assert!(chat.capture_restart_input()?.is_none());
        chat.input_queue.user_turn_pending_start = false;
        let path = chat
            .app_event_tx
            .pasted_images
            .copy(&b"x"[..], Path::new("test.png"))?;
        File::options()
            .write(true)
            .open(&path)?
            .set_len(MAX_IMAGE_BYTES + 1)?;
        chat.bottom_pane.attach_images([path.clone()]);
        assert!(chat.capture_restart_input()?.is_none());
        assert_eq!(chat.bottom_pane.composer_local_image_paths(), vec![path]);
        Ok(())
    }
}
