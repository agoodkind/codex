//! [ag] Prepare MCP instructions and image attachments off the event loop until submission.
//! Cancellation restores the draft; worker notifications from a retired submission are ignored.
//! Preparation is serialized so canceled decodes cannot pile up across retries or thread switches.

use super::*;
use codex_app_server_protocol::ThreadServerChangedNotification;
use codex_protocol::models::ImageDetail;
use codex_protocol::models::ImageReference;
use codex_protocol::user_input::UserInput as CoreUserInput;
use codex_user_input::snapshot_local_user_input;
use tokio::sync::oneshot;

static IMAGE_PREPARATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(super) struct PendingImageSubmission {
    id: uuid::Uuid,
    pub(super) message: UserMessage,
    pub(super) has_commands: bool,
    history_record: UserMessageHistoryRecord,
    source: UserMessageSource,
    // [ag] A transfer can start or finish while the terminal prepares a steer.
    expected_turn: Option<String>,
    server_at_submission: Option<ThreadServerChangedNotification>,
    result: oneshot::Receiver<Result<Vec<UserInput>, String>>,
}

impl PendingImageSubmission {
    // [ag] Both servers can report normal operation if preparation spans the entire update.
    fn is_handoff_steer(&self, current: Option<&ThreadServerChangedNotification>) -> bool {
        let original = self.server_at_submission.as_ref();
        self.expected_turn.is_some()
            && (original.is_some_and(|server| server.retiring)
                || current.is_some_and(|server| server.retiring)
                || original.map(|server| &server.version) != current.map(|server| &server.version))
    }
}

impl ChatWidget {
    pub(super) fn prepare_submission(
        &mut self,
        message: UserMessage,
        history_record: UserMessageHistoryRecord,
        source: UserMessageSource,
        requests: Result<Vec<codex_app_server_protocol::McpCommandResolveParams>, String>,
    ) {
        // [ag] Retain one cancellable draft while the server and image decoder work.
        let id = uuid::Uuid::new_v4();
        let images = message.local_images.clone();
        let remote_bytes = message.remote_image_urls.iter().map(|url| url.len()).sum();
        let snapshot = self.snapshot_local_images;
        let handle = self.mcp_commands.handle.clone();

        let has_commands = !matches!(&requests, Ok(entries) if entries.is_empty());
        let (mut tx, result) = oneshot::channel();
        let events = self.app_event_tx.clone();
        tokio::spawn(async move {
            let prepare = async {
                let requests = requests?;
                let mut inputs = if images.is_empty() {
                    Vec::new()
                } else if snapshot {
                    let permit = IMAGE_PREPARATION.lock().await;
                    tokio::task::spawn_blocking(move || {
                        let _permit = permit;
                        prepare_images(images, remote_bytes)
                    })
                    .await
                    .map_err(|error| format!("Failed to prepare images: {error}"))??
                } else {
                    images
                        .into_iter()
                        .map(|image| UserInput::LocalImage {
                            path: image.path,
                            detail: None,
                        })
                        .collect()
                };
                if !requests.is_empty() {
                    let handle =
                        handle.ok_or("MCP commands are unavailable. Reconnect the server.")?;
                    inputs.extend(mcp_commands::resolve(&handle, requests).await?);
                }
                Ok(inputs)
            };
            let prepared = tokio::select! {
                biased;
                _ = tx.closed() => return,
                result = prepare => result,
            };
            if tx.send(prepared).is_ok() {
                events.send(AppEvent::ImagesPrepared(id));
            }
        });
        self.pending_image_submission = Some(PendingImageSubmission {
            id,
            message,
            has_commands,
            history_record,
            source,
            expected_turn: if matches!(
                source,
                UserMessageSource::DirectEnter | UserMessageSource::QuestionAnswer
            ) {
                self.handoff_turn_id().map(str::to_owned)
            } else {
                None
            },
            server_at_submission: self.thread_server(),
            result,
        });
        self.refresh_pending_input_preview();
        self.request_redraw();
    }

    pub(crate) fn on_images_prepared(&mut self, id: uuid::Uuid) {
        let Some(mut pending) = self
            .pending_image_submission
            .take_if(|pending| pending.id == id)
        else {
            return;
        };
        let current = self.thread_server();
        if pending.is_handoff_steer(current.as_ref())
            && (!current.is_some_and(|server| server.retiring)
                || self.handoff_turn_id() != pending.expected_turn.as_deref())
        {
            self.restore_user_message_to_composer(user_message_for_restore(
                pending.message,
                &pending.history_record,
            ));
            self.refresh_pending_input_preview();
            self.request_redraw();
            return;
        }
        match pending
            .result
            .try_recv()
            .unwrap_or_else(|error| Err(format!("Failed to prepare images: {error}")))
        {
            Ok(images) => {
                let (accepted, _) = self.submit_user_message_with_prepared_images(
                    pending.message,
                    pending.history_record,
                    ShellEscapePolicy::Disallow,
                    pending.source,
                    Some(images),
                );
                if !accepted {
                    self.input_queue.recovered_queue |=
                        self.input_queue.has_queued_follow_up_messages();
                }
            }
            Err(error) => {
                self.input_queue.recovered_queue |=
                    self.input_queue.has_queued_follow_up_messages();
                self.add_error_message(error);
                self.restore_user_message_to_composer(user_message_for_restore(
                    pending.message,
                    &pending.history_record,
                ));
            }
        }
        self.refresh_pending_input_preview();
        self.request_redraw();
    }

    pub(crate) fn hold_cloud_input(&mut self) {
        self.pending_cloud_status = None;
        self.thread_stream_disconnected = true;
        self.requeue_image_submission();
    }

    pub(super) fn requeue_image_submission(&mut self) {
        if let Some(mut pending) = self.pending_image_submission.take() {
            if pending.is_handoff_steer(self.thread_server().as_ref()) {
                self.restore_user_message_to_composer(user_message_for_restore(
                    pending.message,
                    &pending.history_record,
                ));
                self.refresh_pending_input_preview();
                self.request_redraw();
                return;
            }
            self.input_queue
                .queued_user_messages
                .push_front(QueuedUserMessage {
                    source: pending.source,
                    prepared_images: if self.thread_stream_disconnected {
                        pending.result.try_recv().ok().and_then(Result::ok)
                    } else {
                        None
                    },
                    ..QueuedUserMessage::new(pending.message, QueuedInputAction::Literal)
                });
            self.input_queue
                .queued_user_message_history_records
                .push_front(pending.history_record);
            self.refresh_pending_input_preview();
            self.request_redraw();
        }
    }

    pub(super) fn cancel_image_submission(&mut self) -> bool {
        let Some(pending) = self.pending_image_submission.take() else {
            return false;
        };
        self.input_queue.recovered_queue |= self.input_queue.has_queued_follow_up_messages();
        self.restore_user_message_to_composer(user_message_for_restore(
            pending.message,
            &pending.history_record,
        ));
        self.refresh_pending_input_preview();
        self.request_redraw();
        true
    }
}

fn prepare_images(
    images: Vec<LocalImageAttachment>,
    remote_bytes: usize,
) -> Result<Vec<UserInput>, String> {
    // Leave headroom below the WebSocket server's 64 MiB message limit.
    const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
    let mut remaining_image_bytes = MAX_IMAGE_BYTES.saturating_sub(remote_bytes);
    images
        .into_iter()
        .map(|image| {
            let mut input = CoreUserInput::LocalImage {
                path: image.path.clone(),
                // Preserve source pixels; core applies the model-specific resize policy.
                detail: Some(ImageDetail::Original),
            };
            let prepared = (|| -> std::io::Result<()> {
                let too_large =
                    || std::io::Error::other("image attachments exceed the 32 MiB transport limit");
                if std::fs::metadata(&image.path)?.len() > (remaining_image_bytes / 4 * 3) as u64 {
                    return Err(too_large());
                }
                snapshot_local_user_input(&mut input)?;
                if let CoreUserInput::Image {
                    image: ImageReference::Inline { image_url },
                    ..
                } = &input
                {
                    remaining_image_bytes = remaining_image_bytes
                        .checked_sub(image_url.len())
                        .ok_or_else(too_large)?;
                }
                Ok(())
            })();
            prepared.map_err(|error| {
                format!("Failed to prepare image: {}: {error}", image.path.display())
            })?;
            let mut input = UserInput::from(input);
            if let UserInput::Image { detail, .. } = &mut input {
                *detail = None;
            }
            Ok(input)
        })
        .collect()
}

// [ag] An update can start after Enter and before the attachment is ready.
#[tokio::test]
async fn ag_handoff_preserves_a_late_image_steer() {
    assert_image_steer_restored(false).await;
}

#[tokio::test]
async fn ag_handoff_preserves_image_steer_after_server_replacement() {
    assert_image_steer_restored(true).await;
}

#[cfg(test)]
async fn assert_image_steer_restored(transfer_complete: bool) {
    use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
    use pretty_assertions::assert_eq;

    let (mut chat, sender, mut events, mut ops) = make_chatwidget_manual_with_sender().await;
    let owner = BackendId::new();
    let id = ThreadId::new();
    chat.app_event_tx = sender.for_widget(Some(owner));
    chat.thread_id = Some(id);
    let mut server = ThreadServerChangedNotification {
        thread_id: id.to_string(),
        version: "1.0.0+ag.8".into(),
        retiring: false,
        updating: false,
    };
    sender.set_thread_server(owner.thread(id), server.clone());
    chat.turn_lifecycle.start(std::time::Instant::now());
    chat.turn_lifecycle.last_turn_id = Some("original".into());
    chat.snapshot_local_images = false;
    let image = LocalImageAttachment {
        path: PathBuf::from("diagram.png"),
        placeholder: "[Image #1]".into(),
    };
    chat.prepare_submission(
        UserMessage {
            local_images: vec![image.clone()],
            text_elements: vec![TextElement::new(
                (0..image.placeholder.len()).into(),
                Some(image.placeholder.clone()),
            )],
            ..UserMessage::from("[Image #1] use this diagram")
        },
        UserMessageHistoryRecord::UserMessageText,
        UserMessageSource::DirectEnter,
        Ok(Vec::new()),
    );
    server.retiring = true;
    sender.set_thread_server(owner.thread(id), server.clone());
    chat.turn_lifecycle.finish();
    if transfer_complete {
        server.retiring = false;
        server.version = "1.0.0+ag.9".into();
        sender.set_thread_server(owner.thread(id), server);
    }
    loop {
        if let AppEvent::ImagesPrepared(prepared) = events.recv().await.unwrap() {
            chat.on_images_prepared(prepared);
            break;
        }
    }
    assert_eq!(
        chat.bottom_pane.composer_text(),
        "[Image #1] use this diagram"
    );
    assert_eq!(chat.bottom_pane.composer_local_images(), vec![image]);
    assert!(chat.queued_user_message_texts().is_empty());
    assert!(ops.try_recv().is_err());
}
