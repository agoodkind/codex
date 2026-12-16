// [ag] These tests cover suggestion keys, taps, and cancellation.
//! Verify that suggestions preserve the draft until acceptance.

use super::super::tests::new_test_composer;
use super::*;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn request() -> SuggestionRequest {
    SuggestionRequest {
        keys: Default::default(),
        thread_id: ThreadId::new(),
        turn_id: Some("turn".into()),
        summary: None,
        id: Uuid::new_v4(),
        generating: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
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
fn ag_backspace_restores_the_same_suggestion_for_keys_and_taps() {
    use codex_config::types::TuiPromptSuggestionKey;
    use crossterm::event::MouseButton;
    use crossterm::event::MouseEvent;
    use crossterm::event::MouseEventKind;

    for (setting, key) in [
        (TuiPromptSuggestionKey::Tab, Some(KeyCode::Tab)),
        (TuiPromptSuggestionKey::Space, Some(KeyCode::Char(' '))),
        (TuiPromptSuggestionKey::Right, Some(KeyCode::Right)),
        (TuiPromptSuggestionKey::Tab, None),
    ] {
        let (mut composer, _rx) = new_test_composer();
        composer.set_disable_paste_burst(true);
        let mut pending = request();
        pending.keys = crate::prompt_suggestions::SuggestionKeys::resolve(
            setting,
            pending.cancellation.clone(),
        );
        composer.set_prompt_suggestion(pending.clone());
        composer.apply_prompt_suggestion(&pending, Some("Run tests".into()));
        composer.handle_key_event(KeyCode::Char('x').into());
        assert_eq!(composer.visible_prompt_suggestion(), None);
        composer.handle_key_event(KeyCode::Backspace.into());
        assert_eq!(composer.visible_prompt_suggestion(), Some("Run tests"));
        assert!(!pending.cancellation.is_cancelled());
        composer.handle_paste("x".into());
        assert_eq!(composer.visible_prompt_suggestion(), None);
        composer.handle_key_event(KeyCode::Backspace.into());
        assert_eq!(composer.visible_prompt_suggestion(), Some("Run tests"));

        if let Some(code) = key {
            let (result, _) = composer.handle_key_event(code.into());
            assert!(matches!(result, InputResult::None));
            composer.handle_key_event(KeyEvent::new_with_kind(
                code,
                KeyModifiers::NONE,
                KeyEventKind::Repeat,
            ));
        } else {
            let area = Rect::new(0, 0, 60, 8);
            composer.render(area, &mut Buffer::empty(area));
            let (column, row) = composer.cursor_pos(area).expect("composer cursor");
            assert!(composer.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }));
        }
        assert_eq!(composer.current_text(), "Run tests");
        assert!(!pending.cancellation.is_cancelled());
        for _ in "Run tests".chars() {
            composer.handle_key_event(KeyCode::Backspace.into());
        }
        assert_eq!(composer.visible_prompt_suggestion(), Some("Run tests"));
        assert!(composer.accept_visible_prompt_suggestion());
        composer.handle_key_event(KeyCode::Char(' ').into());
        assert_eq!(composer.current_text(), "Run tests ");
    }
}

#[test]
fn ag_progress_never_becomes_a_draft() {
    let (mut composer, _rx) = new_test_composer();
    let pending = request();
    composer.set_prompt_suggestion(pending.clone());
    let area = Rect::new(0, 0, 60, 8);
    let mut buffer = Buffer::empty(area);
    composer.render(area, &mut buffer);
    assert!(
        buffer
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>()
            .contains("Generating suggestion…")
    );
    assert!(composer.suggestion_rows.borrow().is_empty());
    composer.handle_key_event(KeyCode::Tab.into());
    assert!(composer.current_text().is_empty());
    composer.apply_prompt_suggestion(&pending, None);
    assert!(!composer.has_prompt_suggestion());
    assert!(!composer.accept_visible_prompt_suggestion());
}

#[test]
fn ag_escape_and_typing_discard_late_suggestions() {
    let (mut composer, _rx) = new_test_composer();
    composer.set_disable_paste_burst(true);
    let pending = request();
    composer.set_prompt_suggestion(pending.clone());
    composer.handle_key_event(KeyCode::Esc.into());
    assert!(pending.cancellation.is_cancelled());
    composer.handle_key_event(KeyCode::Char('a').into());
    composer.apply_prompt_suggestion(&pending, Some("Late".into()));
    assert_eq!(composer.current_text(), "a");
    composer.handle_key_event(KeyCode::Backspace.into());
    assert_eq!(composer.visible_prompt_suggestion(), None);
}

#[test]
fn ag_pending_suggestion_finishes_behind_typed_and_pasted_text() {
    let (mut composer, _rx) = new_test_composer();
    composer.set_disable_paste_burst(true);
    let pending = request();
    composer.set_prompt_suggestion(pending.clone());
    composer.handle_key_event(KeyCode::Char('a').into());
    composer.handle_paste("b".into());
    composer.apply_prompt_suggestion(&pending, Some("Run tests".into()));
    assert_eq!(composer.current_text(), "ab");
    assert_eq!(composer.visible_prompt_suggestion(), None);
    composer.handle_key_event(KeyCode::Backspace.into());
    composer.handle_key_event(KeyCode::Backspace.into());
    assert_eq!(composer.visible_prompt_suggestion(), Some("Run tests"));
}
