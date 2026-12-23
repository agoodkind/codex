//! [ag] Draft stashing tests.

use super::*;
use crate::bottom_pane::chat_composer::test_support::new_test_composer;
use crate::bottom_pane::chat_composer::tests::test_skill_binding;

#[test]
fn ag_stash_restores_a_rich_draft_after_sending_another_message() {
    let (mut composer, _rx) = new_test_composer();
    let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    composer.set_text_content_with_mention_bindings(
        "Review $audit\n".into(),
        Vec::new(),
        Vec::new(),
        vec![test_skill_binding("audit")],
    );
    composer.set_current_cursor(composer.current_text().len());
    let pasted = "x".repeat(LARGE_PASTE_CHAR_THRESHOLD + 1);
    composer.handle_paste(pasted.clone());
    composer.set_remote_image_urls(vec!["https://example.com/image.png".into()]);
    composer.set_current_cursor(3);
    let original = composer.snapshot_draft();

    assert!(matches!(
        composer.handle_key_event(stash).0,
        InputResult::None
    ));
    assert!(composer.is_empty());
    assert!(
        composer
            .history
            .navigate_up(&composer.app_event_tx)
            .is_none()
    );
    composer.handle_paste("Second draft".into());
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "Second draft");
    let (result, _) = composer.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(result, InputResult::Submitted { text, .. } if text == "Second draft"));

    composer.handle_key_event(stash);
    assert_eq!(composer.snapshot_draft(), original);
    assert_eq!(
        composer.current_text_with_pending(),
        format!("Review $audit\n{pasted}")
    );
    assert_eq!(
        composer.mention_bindings(),
        vec![test_skill_binding("audit")]
    );
}

#[test]
fn ag_stash_flushes_typing_and_preserves_history_search_navigation() {
    let (mut composer, _rx) = new_test_composer();
    let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let search = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    composer.handle_key_event(stash);
    composer.handle_key_event(KeyCode::Char('x').into());
    composer.handle_key_event(stash);
    assert!(composer.is_empty());
    for entry in ["test first", "test second"] {
        composer
            .history
            .record_local_submission(HistoryEntry::new(entry.into()));
    }
    composer.handle_key_event(search);
    composer.handle_key_event(KeyCode::Char('t').into());
    composer.handle_key_event(search);
    assert_eq!(composer.current_text(), "test first");
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "test second");
    composer.handle_key_event(KeyCode::Esc.into());
    composer.handle_key_event(stash);
    assert_eq!(composer.current_text(), "x");
}
