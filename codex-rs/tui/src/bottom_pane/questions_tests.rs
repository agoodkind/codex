//! Question orchestration retains input buffers and renders pending-question summaries.
use super::*;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::unbounded_channel;

// [ag] Restore async answers across CLI replacement without triggering submission.
#[test]
fn ag_cli_restart_keeps_the_open_async_answer() {
    let (tx, _rx) = unbounded_channel();
    let tx = AppEventSender::new(tx);
    let mut pane = super::tests::test_pane(tx.clone());
    let questions = [codex_protocol::items::AsyncUserInputQuestion {
        title: "Which way?".into(),
        options: None,
    }];
    pane.push_async_questions("turn", "question", &questions);
    pane.question_editor().set_expanded(true);
    pane.handle_paste("north".into());
    let encoded = serde_json::to_vec(&pane.question_editor().capture()).unwrap();
    let mut resumed = super::tests::test_pane(tx);
    resumed.push_async_questions("turn", "question", &questions);
    resumed.restore_questions(Some(serde_json::from_slice(&encoded).unwrap()));
    let editor = resumed.question_editor();
    assert!(editor.expanded);
    assert_eq!(editor.composer.current_text(), "north");
    assert!(editor.submission.is_none());
    assert_eq!(editor.unanswered_count(), 1);
}

#[test]
fn questions_flush_buffered_typing_and_record_activity() {
    let (tx, _rx) = unbounded_channel();
    let mut pane = super::tests::test_pane(AppEventSender::new(tx));
    let questions = [codex_protocol::items::AsyncUserInputQuestion {
        title: "Which way?".into(),
        options: None,
    }];
    pane.push_async_questions("turn", "message", &questions);
    pane.questions
        .as_mut()
        .unwrap()
        .set_expanded(/*expanded*/ true);
    pane.handle_paste("pasted ".into());
    assert!(pane.last_composer_activity_at.is_some());
    pane.last_composer_activity_at = None;
    for ch in "answer".chars() {
        pane.handle_key_event(KeyEvent::from(KeyCode::Char(ch)));
    }
    assert!(pane.last_composer_activity_at.is_some());
    std::thread::sleep(paste_burst::PasteBurst::recommended_active_flush_delay());
    assert!(pane.flush_paste_burst_if_due());
    assert_eq!(
        pane.questions.as_ref().unwrap().composer.current_text(),
        "pasted answer"
    );
    pane.questions
        .as_mut()
        .unwrap()
        .set_expanded(/*expanded*/ false);
    pane.push_async_questions("turn", "next", &questions);
    let hint = pane.question_summary().expect("pending questions");
    assert_eq!(hint[0].to_string(), "  ? 2 questions");
    assert!(hint[1].to_string().contains("to answer"));
}

#[test]
fn ag_reopen_restores_question_drafts_and_ignores_skipped_items() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.json");
    let (tx, _rx) = unbounded_channel();
    let sender = AppEventSender::new(tx);
    let open = || {
        let mut pane = super::tests::test_pane(sender.clone());
        pane.question_editor()
            .bind_storage(Some(path.clone()))
            .unwrap();
        pane
    };
    let questions = [codex_protocol::items::AsyncUserInputQuestion {
        title: "Where?".into(),
        options: None,
    }];
    {
        let mut pane = open();
        pane.push_async_questions("turn", "question", &questions);
        pane.question_editor().set_expanded(true);
        let initial = std::fs::read(&path).unwrap();
        for ch in "north".chars() {
            pane.handle_key_event(KeyEvent::from(KeyCode::Char(ch)));
            pane.question_editor().capture();
            assert_eq!(std::fs::read(&path).unwrap(), initial);
        }
    }
    {
        let mut pane = open();
        pane.push_async_questions("turn", "question", &questions);
        let editor = pane.question_editor();
        assert!(editor.expanded);
        assert_eq!(editor.composer.current_text(), "north");
        assert_eq!(editor.unanswered_count(), 1);
        editor.handle_key_event(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char(']'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert_eq!(editor.unanswered_count(), 0);
    }
    let mut pane = open();
    pane.push_async_questions("turn", "question", &questions);
    assert_eq!(pane.question_editor().unanswered_count(), 0);
}
