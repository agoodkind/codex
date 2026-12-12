//! Verify that suggestions preserve the draft until acceptance.

use super::super::tests::new_test_composer;
use super::*;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn request() -> SuggestionRequest {
    SuggestionRequest {
        thread_id: ThreadId::new(),
        turn_id: "turn".into(),
        summary: None,
        id: Uuid::new_v4(),
        cancellation: CancellationToken::new(),
        generation_finished: CancellationToken::new(),
    }
}

#[test]
fn ag_tab_accepts_an_editable_draft_and_enter_submits_it() {
    let (mut composer, _rx) = new_test_composer();
    let pending = request();
    composer.set_prompt_suggestion(pending.clone());
    composer.apply_prompt_suggestion(&pending, Some("Run tests".into()));
    assert!(composer.is_empty());
    let (result, _) = composer.handle_key_event(KeyCode::Tab.into());
    assert!(matches!(result, InputResult::None));
    assert_eq!(composer.current_text(), "Run tests");
    composer.handle_key_event(KeyCode::Backspace.into());
    let (result, _) = composer.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(result, InputResult::Submitted { text, .. } if text == "Run test"));
}

#[test]
fn ag_escape_and_typing_discard_late_suggestions() {
    for key in [KeyCode::Esc, KeyCode::Char('a')] {
        let (mut composer, _rx) = new_test_composer();
        let pending = request();
        composer.set_prompt_suggestion(pending.clone());
        composer.handle_key_event(key.into());
        assert!(pending.cancellation.is_cancelled());
        composer.apply_prompt_suggestion(&pending, Some("Late".into()));
        assert_eq!(composer.visible_prompt_suggestion(), None);
    }
}
