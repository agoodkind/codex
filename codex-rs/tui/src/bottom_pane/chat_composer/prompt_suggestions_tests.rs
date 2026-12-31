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
        manual: false,
        guidance: None,
        empty_history: false,
        keys: Default::default(),
        thread_id: ThreadId::new(),
        turn_id: Some("turn".into()),
        summary: None,
        id: Uuid::new_v4(),
        generating: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
        cancellation: CancellationToken::new(),
    }
}

fn manual_request() -> SuggestionRequest {
    SuggestionRequest {
        manual: true,
        ..request()
    }
}

#[test]
fn ag_suggest_command_never_submits_arguments_as_a_message() {
    for text in ["/suggest", "/suggest extra", "/suggest\nextra"] {
        let (mut composer, _rx) = new_test_composer();
        composer.set_task_running(true);
        composer.insert_str(text);
        let (result, _) = composer.handle_key_event(KeyCode::Enter.into());
        if text == "/suggest" {
            assert!(matches!(
                result,
                InputResult::Command(SlashCommand::Suggest)
            ));
            assert!(composer.is_empty());
        } else {
            assert!(
                matches!(result, InputResult::CommandWithArgs(SlashCommand::Suggest, args, _) if args == "extra")
            );
            assert_eq!(composer.current_text(), text);
        }
    }
}

#[test]
fn ag_manual_suggestion_uses_newest_result_and_restores_previous_suggestion() {
    let (mut composer, _rx) = new_test_composer();
    let automatic = request();
    composer.set_prompt_suggestion(automatic.clone());
    composer.apply_prompt_suggestion(&automatic, Some("Old".into()));
    let first = manual_request();
    composer.set_prompt_suggestion(first.clone());
    let second = manual_request();
    composer.set_prompt_suggestion(second.clone());
    assert!(first.cancellation.is_cancelled());
    composer.apply_prompt_suggestion(&first, Some("Late".into()));
    assert!(composer.is_empty());
    assert_eq!(composer.visible_prompt_suggestion(), None);
    composer.apply_prompt_suggestion(&second, Some("New".into()));
    assert_eq!(composer.current_text(), "New");
    for _ in "New".chars() {
        composer.handle_key_event(KeyCode::Backspace.into());
    }
    assert_eq!(composer.visible_prompt_suggestion(), Some("Old"));
}

#[test]
fn ag_manual_suggestion_yields_to_typing_and_paste() {
    for paste in [false, true] {
        let (mut composer, _rx) = new_test_composer();
        let automatic = request();
        composer.set_prompt_suggestion(automatic.clone());
        let manual = manual_request();
        composer.set_prompt_suggestion(manual.clone());
        assert!(automatic.cancellation.is_cancelled());
        if paste {
            composer.handle_paste("x".into());
        } else {
            composer.handle_key_event(KeyCode::Char('x').into());
        }
        assert!(manual.cancellation.is_cancelled());
        composer.apply_prompt_suggestion(&manual, Some("Late".into()));
        composer.flush_pending_paste_burst();
        assert_eq!(composer.current_text(), "x");
        composer.handle_key_event(KeyCode::Backspace.into());
        assert_eq!(composer.visible_prompt_suggestion(), None);
    }
}

#[tokio::test]
async fn ag_manual_suggestion_owns_escape_during_a_turn() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut pane = crate::bottom_pane::tests::test_pane(AppEventSender::new(tx));
    pane.set_task_running(true);
    let manual = manual_request();
    pane.set_prompt_suggestion(manual.clone());
    let area = Rect::new(0, 0, 60, 8);
    let mut buffer = Buffer::empty(area);
    pane.composer.render(area, &mut buffer);
    assert!(
        buffer
            .content
            .iter()
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>()
            .contains("Generating suggestion…")
    );
    let escape = KeyCode::Esc.into();
    assert!(!pane.should_interrupt_running_task(escape));
    pane.handle_key_event(escape);
    assert!(manual.cancellation.is_cancelled());
    assert!(pane.should_interrupt_running_task(escape));
}

#[test]
fn ag_manual_suggestion_failure_restores_ready_suggestion() {
    let (mut composer, _rx) = new_test_composer();
    let automatic = request();
    composer.set_prompt_suggestion(automatic.clone());
    composer.apply_prompt_suggestion(&automatic, Some("Old".into()));
    let manual = manual_request();
    composer.set_prompt_suggestion(manual.clone());
    composer.apply_prompt_suggestion(&manual, None);
    assert_eq!(composer.visible_prompt_suggestion(), Some("Old"));
    assert!(composer.is_empty());
}

#[test]
fn ag_stash_cancels_the_old_suggestion_without_accepting_late_text() {
    let (mut composer, _rx) = new_test_composer();
    let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let suggestion = request();
    composer.set_prompt_suggestion(suggestion.clone());
    composer.insert_str("Review this");
    composer.handle_key_event(stash);
    let area = Rect::new(0, 0, 60, 8);
    let placeholder = "1 message stashed";
    for ready in [false, true] {
        if ready {
            composer.apply_prompt_suggestion(&suggestion, Some("Run tests".into()));
        }
        let mut buffer = Buffer::empty(area);
        composer.render(area, &mut buffer);
        let (x, y) = composer.cursor_pos(area).expect("composer cursor");
        for (offset, ch) in placeholder.chars().enumerate() {
            let cell = &buffer[(x + offset as u16, y)];
            assert_eq!(cell.symbol(), ch.to_string());
            assert!(cell.modifier.contains(Modifier::DIM));
        }
        composer.handle_key_event(KeyCode::Tab.into());
        assert!(composer.is_empty());
    }
    assert!(suggestion.cancellation.is_cancelled());
    let fresh = request();
    composer.set_prompt_suggestion(fresh.clone());
    composer.apply_prompt_suggestion(&fresh, Some("Check formatting".into()));
    assert_eq!(
        composer.visible_prompt_suggestion(),
        Some("Check formatting")
    );
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "Review this");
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
        pending.keys =
            crate::prompt_suggestions::resolve_keys(setting, pending.cancellation.clone());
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
fn ag_title_progress_hides_suggestions_without_accepting_or_canceling_them() {
    use codex_config::types::TuiPromptSuggestionKey;

    for (setting, key, expected) in [
        (TuiPromptSuggestionKey::Tab, KeyCode::Tab, ""),
        (TuiPromptSuggestionKey::Space, KeyCode::Char(' '), " "),
    ] {
        let (mut composer, _rx) = new_test_composer();
        composer.set_disable_paste_burst(true);
        let mut pending = request();
        pending.keys =
            crate::prompt_suggestions::resolve_keys(setting, pending.cancellation.clone());
        composer.set_prompt_suggestion(pending.clone());
        let area = Rect::new(0, 0, 60, 8);
        let (x, y) = composer.cursor_pos(area).expect("composer cursor");
        let input_line = |composer: &ChatComposer| {
            let mut buffer = Buffer::empty(area);
            composer.render(area, &mut buffer);
            (x..area.right())
                .map(|column| buffer[(column, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        };
        assert_eq!(input_line(&composer), "Generating suggestion…");
        composer.fork.generating_title = true;
        assert_eq!(input_line(&composer), "Generating title…");
        composer.apply_prompt_suggestion(&pending, Some("Run tests".into()));
        assert_eq!(input_line(&composer), "Generating title…");
        assert!(composer.fork.suggestion_rows.borrow().is_empty());
        composer.handle_key_event(key.into());
        assert_eq!(composer.current_text(), expected);
        composer.handle_key_event(KeyCode::Char('x').into());
        assert_eq!(input_line(&composer), format!("{expected}x"));
        composer.clear_for_ctrl_c();
        assert_eq!(input_line(&composer), "Generating title…");
        composer.fork.generating_title = false;
        assert_eq!(input_line(&composer), "Run tests");
        composer.handle_key_event(key.into());
        assert_eq!(composer.current_text(), "Run tests");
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
            .map(ratatui::buffer::Cell::symbol)
            .collect::<String>()
            .contains("Generating suggestion…")
    );
    assert!(composer.fork.suggestion_rows.borrow().is_empty());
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
