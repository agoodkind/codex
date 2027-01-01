//! [ag] Restart a local CLI with its draft and unsent commands. The server
//! keeps the running turn and any messages it already accepted.

use super::ChatWidget;
use super::user_messages::MessageDelivery;
use super::user_messages::QueuedUserMessage;
use super::user_messages::ThreadInputState;
use super::user_messages::UserMessageHistoryRecord;
use super::user_messages::UserMessageSource;
use crate::bottom_pane::ComposerDraftSnapshot;
use crate::bottom_pane::QueuedInputAction;
use crate::cli_restart::SideDraft;
use crate::clipboard_paste::PastedImages;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codex_app_server_protocol::UserInput;
use codex_protocol::config_types::ModeKind;
use codex_protocol::delegation::DelegationMode;
use codex_protocol::openai_models::ReasoningEffort;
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

mod saved_state; // [ag] Keep the saved input format separate from the live editor.

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct RestartInput {
    #[serde(default)]
    sides: Vec<SideDraft>,
    // JSON object keys cannot represent the settings in a coordinated mode.
    #[serde(default, skip_serializing_if = "empty_efforts")]
    coordinated_efforts: saved_state::Preference<Vec<(DelegationMode, ReasoningEffort)>>,
    draft: Option<ComposerDraftSnapshot>,
    #[serde(with = "saved_state")]
    pub(crate) state: saved_state::Input,
    images: HashMap<PathBuf, RestartImage>,
    #[serde(default)]
    forms: Vec<crate::bottom_pane::RestartForm>,
}

fn empty_efforts(value: &saved_state::Preference<Vec<(DelegationMode, ReasoningEffort)>>) -> bool {
    matches!(value, saved_state::Preference::Known(entries) if entries.is_empty())
}

impl RestartInput {
    fn restore_preferences(&mut self, chat: &mut ChatWidget) {
        self.state.warn(chat);
        let saved_state::Preference::Known(entries) = &mut self.coordinated_efforts else {
            chat.add_warning_message(
                "Codex could not restore the saved Delegation reasoning efforts.".into(),
            );
            return;
        };
        for (mode, effort) in entries.drain(..) {
            self.state
                .effort_before_persistent
                .insert(ModeKind::Coordinated(mode), effort);
        }
    }

    // One clipboard image may occur in both the draft and a recall entry.
    fn visit_paths(&mut self, mut visit: impl FnMut(&mut PathBuf)) {
        for side in &mut self.sides {
            let message = match side {
                SideDraft::Opening { message, .. }
                | SideDraft::Creating {
                    message: Some(message),
                    ..
                } => message,
                SideDraft::Creating { message: None, .. } => continue,
            };
            for image in &mut message.local_images {
                visit(&mut image.path);
            }
        }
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
        if let Some(stash) = &mut self.state.stashed_draft {
            for path in &mut stash.local_image_paths {
                visit(path);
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
        let state = &mut self.state.live;
        for message in state
            .rejected_steers_queue
            .iter_mut()
            .chain(state.safety_buffering_prompt.iter_mut())
            .chain(state.initial_user_message.iter_mut())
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
    // [ag] Keep local edits in place until the terminal finishes processing them.
    pub(crate) fn can_capture_restart_input(&self) -> bool {
        self.bottom_pane.can_restart_with_draft()
            && !self.permission_popup_pending
            && self.initial_user_message.is_none()
            && self.pending_image_submission.is_none()
            && self.pending_image_paste.is_none()
            && self.pending_clipboard.is_none()
            && !self.thread_stream_disconnected
            && self.dot_retry_draft.is_none()
    }

    pub(crate) fn capture_restart_input(
        &mut self,
        sides: Vec<SideDraft>,
    ) -> io::Result<Option<RestartInput>> {
        if !self.can_capture_restart_input() {
            return Ok(None);
        }

        // Flush buffered keystrokes before recording the cursor and placeholder ranges.
        let draft = self.composer_draft_snapshot();
        let Some(mut state) = self.capture_thread_input_state() else {
            return Ok(None);
        };
        state.composer = None;
        if !state.user_turn_pending_start {
            state.safety_buffering_prompt = None;
        }
        self.snapshot_for_restart(state, Some(draft), sides)
    }

    pub(crate) fn snapshot_parked(
        &self,
        input: &ThreadInputState,
    ) -> io::Result<Option<RestartInput>> {
        self.snapshot_for_restart(input.clone(), None, Vec::new())
    }

    pub(super) fn snapshot_for_restart(
        &self,
        mut state: ThreadInputState,
        draft: Option<ComposerDraftSnapshot>,
        sides: Vec<SideDraft>,
    ) -> io::Result<Option<RestartInput>> {
        if state
            .composer
            .as_ref()
            .is_some_and(|draft| draft.disconnected_command.is_some())
        {
            return Ok(None);
        }
        // A startup confirmation still owns the visible draft. Leave it editable on restart.
        state.startup_submission = None;
        // [ag] Keep the original turn for receipt checks and preserve literal input.
        codex_input_dispatch::waiting::prepend_records(
            &mut state.queued_user_messages,
            &mut state.queued_user_message_history_records,
            state.pending_steers.drain(..).map(|steer| {
                let message = QueuedUserMessage {
                    source: steer.source,
                    delivery: match steer.admitted_turn_id {
                        Some(turn_id) => MessageDelivery::HeldSteer {
                            turn_id,
                            client_id: steer.client_id,
                        },
                        None => MessageDelivery::Unconfirmed(Some(steer.client_id)),
                    },
                    ..QueuedUserMessage::new(steer.user_message, QueuedInputAction::Literal)
                };
                (message, steer.history_record)
            }),
        );
        state.submit_pending_steers_after_interrupt = false;
        if state.user_turn_pending_start {
            if let Some(prompt) = state.safety_buffering_prompt.take() {
                state.queued_user_messages.push_front(QueuedUserMessage {
                    source: state.safety_buffering_source,
                    delivery: MessageDelivery::Unconfirmed(
                        state.pending_user_message_client_id.take(),
                    ),
                    ..QueuedUserMessage::new(prompt, QueuedInputAction::Literal)
                });
                state
                    .queued_user_message_history_records
                    .push_front(UserMessageHistoryRecord::UserMessageText);
            }
            state.user_turn_pending_start = false;
            state.pending_user_message_client_id = None;
        }
        if self.input_queue.rate_limit_recovery_pending || self.input_queue.suppress_queue_autosend
        {
            state.recovered_queue |= !state.queued_user_messages.is_empty();
        }
        for message in &mut state.queued_user_messages {
            match &message.delivery {
                MessageDelivery::AwaitingAttachment(op) => {
                    let crate::app_command::AppCommand::UserTurn {
                        client_user_message_id,
                        ..
                    } = op.as_ref()
                    else {
                        return Ok(None);
                    };
                    message.delivery =
                        MessageDelivery::Unconfirmed(Some(client_user_message_id.clone()));
                }
                MessageDelivery::AwaitingDispatch(receipt) => {
                    use codex_input_dispatch::recovery::SnapshotDelivery;

                    message.delivery = match codex_input_dispatch::recovery::snapshot_dispatch(
                        receipt.get().and_then(Option::as_ref),
                    ) {
                        SnapshotDelivery::Unconfirmed(id) => {
                            MessageDelivery::Unconfirmed(Some(id.clone()))
                        }
                        SnapshotDelivery::Unsent => {
                            state.recovered_queue = true;
                            MessageDelivery::Unsent
                        }
                    };
                }
                _ => {}
            }
        }
        let forms = std::mem::take(&mut state.restart_forms);
        let mut coordinated_efforts = Vec::new();
        state.effort_before_persistent.retain(|mode, effort| {
            if let ModeKind::Coordinated(settings) = mode {
                coordinated_efforts.push((*settings, effort.clone()));
                return false;
            }
            true
        });
        let mut input = RestartInput {
            coordinated_efforts: saved_state::Preference::Known(coordinated_efforts),
            sides,
            forms,
            draft,
            state: saved_state::Input::new(state),
            images: HashMap::new(),
        };
        if !input.capture_images(&self.app_event_tx.pasted_images)? {
            return Ok(None);
        }
        Ok(Some(input))
    }

    pub(crate) fn restore_parked(
        &mut self,
        mut input: RestartInput,
    ) -> io::Result<ThreadInputState> {
        if input.draft.is_some() {
            return Err(io::Error::other(
                "Cannot restore an active draft as a parked chat",
            ));
        }
        input.restore_images(&self.app_event_tx.pasted_images)?;
        input.restore_preferences(self);
        input.state.restart_forms = input.forms;
        input.state.reconnect_pending |= input.state.has_unconfirmed_messages();
        Ok(input.state.live)
    }

    pub(crate) fn restore_restart_input(
        &mut self,
        mut input: RestartInput,
    ) -> io::Result<Vec<SideDraft>> {
        input.restore_images(&self.app_event_tx.pasted_images)?;
        input.restore_preferences(self);
        self.restore_cloud_switch_draft(
            input
                .draft
                .ok_or_else(|| io::Error::other("Missing active draft in CLI restart"))?,
        );
        self.restore_update_forms(input.forms);
        let mut saved = input.state.live;
        self.effort_before_persistent
            .extend(saved.effort_before_persistent);
        self.bottom_pane.set_stashed_draft(saved.stashed_draft);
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
        self.mark_update_receipts();
        self.warn_unconfirmed_input(true);
        self.refresh_pending_input_preview();
        self.request_redraw();
        Ok(input.sides)
    }
}

#[cfg(test)]
mod delegation_tests;

#[cfg(test)]
mod preference_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bottom_pane::QueuedInputAction;
    use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
    use crate::chatwidget::user_messages::QueuedUserMessage;
    use crate::chatwidget::user_messages::UserMessage;
    use codex_protocol::user_input::TextElement;
    use crossterm::event::KeyCode;
    use crossterm::event::KeyEvent;
    use crossterm::event::KeyModifiers;
    use pretty_assertions::assert_eq;

    #[tokio::test]
    async fn ag_stash_returns_once_after_send_or_queue() {
        for queued in [false, true] {
            let (mut chat, _tx, _events, mut ops) = make_chatwidget_manual_with_sender().await;
            if !queued {
                chat.thread_id = Some(codex_protocol::ThreadId::new());
            }
            chat.apply_external_edit("original draft".into());
            chat.bottom_pane.set_composer_cursor(3);
            chat.handle_key_event(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
            chat.apply_external_edit("second".into());
            chat.handle_key_event(KeyCode::Enter.into());
            let restored = chat.composer_draft_snapshot();
            assert_eq!(restored.text, "original draft");
            assert_eq!(restored.cursor, 3);
            assert!(chat.stashed_draft().is_none());
            if queued {
                assert_eq!(
                    chat.input_queue.queued_user_messages[0].user_message.text,
                    "second"
                );
            } else {
                assert!(
                    std::iter::from_fn(|| ops.try_recv().ok())
                        .any(|op| matches!(op, crate::app_command::AppCommand::UserTurn { .. }))
                );
            }
        }
    }

    #[tokio::test]
    async fn ag_stash_survives_a_rejected_send() {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.thread_id = Some(codex_protocol::ThreadId::new());
        chat.apply_external_edit("first".into());
        let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        chat.handle_key_event(stash);
        chat.set_model("");
        chat.apply_external_edit("second".into());
        chat.handle_key_event(KeyCode::Enter.into());
        assert_eq!(chat.composer_text_with_pending(), "second");
        chat.apply_external_edit(String::new());
        chat.handle_key_event(stash);
        assert_eq!(chat.composer_text_with_pending(), "first");
    }

    #[tokio::test]
    async fn ag_reconnect_keeps_cursor_and_stash_together() {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.apply_external_edit("saved".into());
        let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        chat.handle_key_event(stash);
        chat.apply_external_edit("unsent".into());
        chat.bottom_pane.set_composer_cursor(2);
        let input = chat.capture_thread_input_state();
        let (mut resumed, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        resumed.restore_reconnected_input(input, &[]);
        let draft = resumed.composer_draft_snapshot();
        assert_eq!(draft.text, "unsent");
        assert_eq!(draft.cursor, 2);
        resumed.apply_external_edit(String::new());
        resumed.handle_key_event(stash);
        assert_eq!(resumed.composer_draft_snapshot().text, "saved");
    }

    #[tokio::test]
    async fn ag_update_keeps_the_open_plan_choice() -> io::Result<()> {
        use crate::app_event::AppEvent;
        use crate::slash_command::SlashCommand;
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.dispatch_command(SlashCommand::Plan);
        chat.on_plan_item_completed("Keep this plan".into());
        chat.open_plan_implementation_prompt();
        chat.handle_key_event(KeyCode::Down.into());
        chat.handle_key_event(KeyCode::Down.into());
        let forms = chat.reconnect_forms();
        let saved = chat.capture_restart_input(Vec::new())?.expect("open plan");
        for restart in [true, false] {
            let (mut resumed, _tx, mut events, _ops) = make_chatwidget_manual_with_sender().await;
            resumed.dispatch_command(SlashCommand::Plan);
            if restart {
                resumed
                    .restore_restart_input(serde_json::from_slice(&serde_json::to_vec(&saved)?)?)?;
            } else {
                resumed.restore_reconnect_forms(forms.clone());
            }
            assert!(resumed.bottom_pane.has_active_view());
            resumed.handle_key_event(KeyCode::Enter.into());
            assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|event|
                matches!(event, AppEvent::ImplementPlanInFreshSession { plan } if plan == "Keep this plan")));
        }
        Ok(())
    }

    #[tokio::test]
    async fn ag_cli_restart_restores_stashed_images_in_active_and_parked_chats() -> io::Result<()> {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        let registry = chat.app_event_tx.pasted_images.clone();
        let source = registry.copy(&b"stashed image"[..], Path::new("draft.png"))?;
        chat.bottom_pane.attach_images([source]);
        let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
        chat.handle_key_event(stash);
        let parked = chat.capture_thread_input_state().expect("parked chat");
        assert!(parked.has_restart_input());
        let saved = chat.snapshot_parked(&parked)?.expect("parked stash");
        let parked_bytes = serde_json::to_vec(&saved)?;
        let active = chat
            .capture_restart_input(Vec::new())?
            .expect("active stash");
        let active_bytes = serde_json::to_vec(&active)?;
        registry.clear();

        for (is_active, bytes) in [(true, active_bytes), (false, parked_bytes)] {
            let (mut resumed, _tx, _events, mut ops) = make_chatwidget_manual_with_sender().await;
            let input: RestartInput = serde_json::from_slice(&bytes)?;
            if is_active {
                resumed.restore_restart_input(input)?;
            } else {
                let state = resumed.restore_parked(input)?;
                resumed.restore_thread_input_state(
                    Some(state),
                    crate::chatwidget::ThreadInputStateRestoreMode {
                        preserve_in_flight_turn: true,
                    },
                );
            }
            assert!(resumed.bottom_pane.composer_is_empty());
            resumed.handle_key_event(stash);
            let paths = resumed.bottom_pane.composer_local_image_paths();
            assert_eq!(paths.len(), 1);
            assert_eq!(std::fs::read(&paths[0])?, b"stashed image");
            assert!(ops.try_recv().is_err());
        }
        Ok(())
    }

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
            .capture_restart_input(Vec::new())?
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
        let input = chat
            .capture_restart_input(Vec::new())?
            .expect("capture the queue");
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
    async fn ag_cli_restart_preserves_a_parked_answer_without_submitting_it() -> io::Result<()> {
        use crate::bottom_pane::UserInputRequest;
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        let request = UserInputRequest {
            request_id: codex_app_server_protocol::RequestId::Integer(32),
            thread_id: codex_protocol::ThreadId::new(),
            is_blocking: true,
            questions: vec![codex_app_server_protocol::ToolRequestUserInputQuestion {
                id: "answer".into(),
                header: "Destination".into(),
                question: "Where should I save the report?".into(),
                is_other: false,
                is_secret: false,
                options: None,
            }],
        };
        chat.bottom_pane.push_user_input_request(request.clone());
        chat.bottom_pane.handle_paste("partial answer".into());
        let state = chat.capture_thread_input_state().unwrap();
        assert!(state.has_restart_input());
        let saved = chat.snapshot_parked(&state)?.expect("parked answer");
        let (mut resumed, _tx, _events, mut ops) = make_chatwidget_manual_with_sender().await;
        let restored =
            resumed.restore_parked(serde_json::from_slice(&serde_json::to_vec(&saved)?)?)?;
        resumed.restore_thread_input_state(
            Some(restored),
            crate::chatwidget::ThreadInputStateRestoreMode {
                preserve_in_flight_turn: true,
            },
        );
        resumed.bottom_pane.push_user_input_request(request);
        let forms = resumed.bottom_pane.restart_forms();
        assert_eq!(forms.len(), 1);
        assert!(serde_json::to_string(&forms)?.contains("partial answer"));
        assert!(ops.try_recv().is_err());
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
        let (mut resumed, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        let restored = resumed.restore_parked(serde_json::from_slice(&encoded)?)?;
        assert_eq!(
            restored.composer.as_ref().expect("draft").text,
            "parked draft"
        );
        assert_eq!(restored.queued_user_messages, parked.queued_user_messages);
        parked.user_turn_pending_start = true;
        parked.pending_user_message_client_id = Some("receipt".into());
        parked.safety_buffering_prompt = Some(UserMessage::from("in flight"));
        let input = chat.snapshot_parked(&parked)?.expect("pending request");
        let mut restored = resumed.restore_parked(input)?;
        assert_eq!(
            restored.queued_user_messages[0].unconfirmed_user_message_id(),
            Some("receipt")
        );
        restored.reconcile_confirmed_messages(&["receipt".into()]);
        assert_eq!(restored.queued_user_messages, parked.queued_user_messages);
        Ok(())
    }

    #[tokio::test]
    async fn ag_cli_restart_keeps_in_flight_input_and_defers_oversized_pastes() -> io::Result<()> {
        let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        chat.input_queue.user_turn_pending_start = true;
        chat.safety_buffering_prompt = Some(UserMessage::from("/already submitted"));
        chat.input_queue.pending_user_message_client_id = Some("submitted".into());
        let input = chat
            .capture_restart_input(Vec::new())?
            .expect("capture pending first turn");
        let (mut resumed, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
        resumed.restore_restart_input(serde_json::from_slice(&serde_json::to_vec(&input)?)?)?;
        assert!(!resumed.maybe_send_next_queued_input());
        assert_eq!(
            resumed.input_queue.queued_user_messages[0].action,
            QueuedInputAction::Literal
        );
        resumed.reconcile_recovered_messages(&["submitted".into()]);
        assert!(resumed.input_queue.queued_user_messages.is_empty());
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
        assert!(chat.capture_restart_input(Vec::new())?.is_none());
        assert_eq!(chat.bottom_pane.composer_local_image_paths(), vec![path]);
        Ok(())
    }
}
