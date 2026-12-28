//! [ag] Questions remain actionable independently of their originating turn.

use super::*;
use codex_app_server_protocol::ThreadItem;
use codex_config::config_toml::QuestionMode;
use codex_protocol::items::AsyncUserInputQuestion;
use pretty_assertions::assert_eq;

fn question() -> AsyncUserInputQuestion {
    AsyncUserInputQuestion {
        title: "Which region?".into(),
        options: None,
    }
}

#[tokio::test]
async fn ag_unanswered_questions_survive_turn_end_and_accept_a_late_answer() {
    for mode in [QuestionMode::Open, QuestionMode::Shortcut] {
        let (mut chat, _rx, mut ops) = make_chatwidget_manual(None).await;
        chat.thread_id = Some(ThreadId::new());
        chat.local_settings.question_mode = mode;
        handle_turn_started(&mut chat, "turn");
        chat.add_async_questions("question", &[question()]);
        let open = mode == QuestionMode::Open;
        assert_eq!(chat.bottom_pane.question_editor().expanded, open);
        if open {
            chat.bottom_pane.handle_paste("Europe".into());
        }
        handle_turn_completed(&mut chat, "turn", None);
        assert_eq!(chat.bottom_pane.question_editor().expanded, open);
        if !open {
            let footer = render_bottom_popup(&chat, 80);
            assert!(footer.contains("to answer"), "{footer}");
            chat.handle_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
            chat.bottom_pane.handle_paste("Europe".into());
        }
        assert!(chat.bottom_pane.composer_text().is_empty());
        assert!(render_bottom_popup(&chat, 80).contains("Europe"));
        chat.handle_key_event(KeyCode::Enter.into());
        let Op::UserTurn { items, .. } = ops.try_recv().expect("new turn") else {
            panic!("expected a user turn")
        };
        let [UserInput::Text { text, .. }] = items.as_slice() else {
            panic!("expected answer text")
        };
        let replies = crate::async_question_reply::parse(text).expect("answer");
        assert_eq!(replies[0].answer, "Europe");
        assert_eq!(chat.bottom_pane.question_editor().unanswered_count(), 0);
    }
}

#[tokio::test]
async fn ag_skip_reports_the_question_without_starting_a_turn() {
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.local_settings.question_mode = QuestionMode::Open;
    let mut turn = app_server_turn("original", AppServerTurnStatus::Completed, None, None);
    turn.items.push(ThreadItem::untimed(
        AppServerThreadItemPayload::AgentMessage {
            file_environment: None,
            moderation: None,
            id: "question".into(),
            text: "Which region?".into(),
            phase: None,
            memory_citation: None,
            delivery: Some(codex_app_server_protocol::AgentMessageDelivery::Async),
            questions: Some(vec![question()]),
            intelligent_ui: None,
        },
    ));
    chat.replay_thread_turns(vec![turn.clone()], ReplayKind::ResumeInitialMessages);
    assert!(chat.bottom_pane.question_editor().expanded);
    let stale_draft = chat.bottom_pane.question_editor().capture();
    chat.handle_key_event(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    let reply = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::SkipQuestion {
                thread_id: id,
                turn_id,
                reply,
            } if id == thread_id && turn_id == "original" => Some(reply),
            _ => None,
        })
        .expect("skip recorded in the same chat");
    assert!(reply.contains("Which region?"));
    assert!(reply.contains("The user skipped this question"));
    assert!(ops.try_recv().is_err());
    chat.bottom_pane.restore_questions(Some(stale_draft));
    assert_eq!(chat.bottom_pane.question_editor().unanswered_count(), 0);
    turn.items.push(ThreadItem::untimed(
        AppServerThreadItemPayload::UserMessage {
            id: "skip".into(),
            client_id: None,
            content: vec![AppServerUserInput::Text {
                text: reply,
                text_elements: vec![],
            }],
        },
    ));
    let (mut reopened, _events, mut ops) = make_chatwidget_manual(None).await;
    reopened.thread_id = Some(thread_id);
    reopened.local_settings.question_mode = QuestionMode::Open;
    reopened.replay_thread_turns(vec![turn], ReplayKind::ResumeInitialMessages);
    assert_eq!(reopened.bottom_pane.question_editor().unanswered_count(), 0);
    assert!(ops.try_recv().is_err());
}

#[tokio::test]
async fn ag_last_skip_does_not_send_or_queue_earlier_drafts() {
    for queue in [false, true] {
        let (mut chat, _rx, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
        chat.thread_id = Some(ThreadId::new());
        chat.on_task_started();
        chat.add_async_questions("m", &[question(), question()]);
        chat.handle_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        chat.bottom_pane.handle_paste("Linux".into());
        chat.handle_key_event(if queue {
            KeyCode::Tab.into()
        } else {
            KeyCode::Enter.into()
        });
        render_bottom_popup(&chat, /*width*/ 80);
        chat.bottom_pane.handle_paste("Nightly".into());
        let skip = KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL);
        chat.bottom_pane.question_editor().delivery_enabled = false;
        chat.handle_key_event(skip);
        assert_no_submit_op(&mut ops);
        assert!(chat.input_queue.queued_user_messages.is_empty());
        chat.bottom_pane.question_editor().delivery_enabled = true;
        let panel = render_bottom_popup(&chat, /*width*/ 80);
        assert!(
            panel.contains("Nightly") && panel.contains("skip"),
            "{panel}"
        );
        chat.handle_key_event(skip);
        assert_no_submit_op(&mut ops);
        assert!(chat.input_queue.queued_user_messages.is_empty());
        assert!(render_bottom_popup(&chat, 80).contains("Linux"));
    }
}
