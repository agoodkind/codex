//! [ag] Fork additions to `image_submission`.

use super::*;

#[cfg(test)]
pub(in crate::chatwidget) async fn assert_image_steer_restored(transfer_complete: bool) {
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

impl PendingImageSubmission {
    // [ag] Both servers can report normal operation if preparation spans the entire update.
    pub(in crate::chatwidget) fn is_handoff_steer(
        &self,
        current: Option<&ThreadServerChangedNotification>,
    ) -> bool {
        let original = self.server_at_submission.as_ref();
        self.expected_turn.is_some()
            && (original.is_some_and(|server| server.retiring)
                || current.is_some_and(|server| server.retiring)
                || original.map(|server| &server.version) != current.map(|server| &server.version))
    }
}
