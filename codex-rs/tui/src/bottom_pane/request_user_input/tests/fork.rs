use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_restart_restores_only_the_pending_answer_without_submitting() {
    let (tx, mut rx) = test_sender();
    let request = request_event("same", vec![question_without_options("q1", "Notes")]);
    let mut original = RequestUserInputOverlay::new(request.clone(), tx.clone(), true, false, true);
    original.handle_paste("unfinished answer".into());
    original.composer.set_current_cursor(4);
    let encoded = serde_json::to_vec(&original.restart_form().unwrap()).unwrap();
    let saved = serde_json::from_slice(&encoded).unwrap();
    let mut other = request.clone();
    other.request_id = RequestId::String("another".into());
    let mut unrelated = RequestUserInputOverlay::new(other, tx.clone(), true, false, true);
    assert!(!unrelated.restore_restart_form(&saved));
    assert!(unrelated.composer.current_text().is_empty());
    let mut restored = RequestUserInputOverlay::new(request, tx, true, false, true);
    assert!(restored.restore_restart_form(&saved));
    assert_eq!(restored.composer.current_text(), "unfinished answer");
    assert_eq!(restored.composer.current_cursor(), 4);
    assert_eq!(restored.unanswered_count(), 1);
    assert!(rx.try_recv().is_err());
}

#[test]
fn ag_blocking_picker_waits_past_the_answer_timeout() {
    let (tx, mut rx) = test_sender();
    let mut overlay = RequestUserInputOverlay::new(
        request_event("turn-1", vec![question_with_options("q1", "First")]),
        tx,
        /*has_input_focus*/ true,
        /*enhanced_keys_supported*/ false,
        /*disable_paste_burst*/ false,
    );
    let now = Instant::now() + AUTO_RESOLUTION_HIDDEN_GRACE + AUTO_RESOLUTION_VISIBLE_COUNTDOWN;
    overlay.pre_draw_tick(now);
    assert!(!overlay.done);
    assert!(rx.try_recv().is_err());
    overlay.handle_key_event(KeyEvent::from(KeyCode::Enter));
    let (_, _, response) = expect_user_input_answer(rx.try_recv().expect("selected answer"));
    assert_eq!(response.answers["q1"].answers, vec!["Option 1"]);
}
