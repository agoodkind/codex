use super::*;
use crate::bottom_pane::chat_composer::test_support::new_test_composer;
use crate::render::renderable::Renderable;
use pretty_assertions::assert_eq;

fn draft(text: &str) -> ChatComposer {
    let (mut composer, _rx) = new_test_composer();
    composer.set_disable_paste_burst(true);
    for ch in text.chars() {
        composer.handle_key_event(KeyCode::Char(ch).into());
    }
    composer
}

#[test]
fn ag_emoji_arrows_choose_a_common_emoji_before_queueing() {
    let mut composer = draft("Nice :");
    composer.set_task_running(true);
    assert!(composer.popup_active());
    for key in [KeyCode::Down, KeyCode::Down, KeyCode::Up, KeyCode::Tab] {
        assert_eq!(composer.handle_key_event(key.into()).0, InputResult::None);
    }
    assert_eq!(composer.current_text(), "Nice ❤️");
    assert!(!composer.popup_active());
    assert!(matches!(
        composer.handle_key_event(KeyCode::Tab.into()).0,
        InputResult::Queued {text, ..} if text == "Nice ❤️"
    ));
}

#[test]
fn ag_emoji_search_accepts_shortcodes_aliases_and_fuzzy_names() {
    for (query, emoji) in [
        (":+1", "👍"),
        (":hooray", "🙌"),
        (":thmbsup", "👍"),
        (":rocket", "🚀"),
    ] {
        let mut composer = draft(query);
        assert_eq!(
            composer.handle_key_event(KeyCode::Enter.into()).0,
            InputResult::None
        );
        assert_eq!(composer.current_text(), emoji);
        assert!(matches!(
            composer.handle_key_event(KeyCode::Enter.into()).0,
            InputResult::Submitted {text, ..} if text == emoji
        ));
    }
}

#[test]
fn ag_emoji_selection_preserves_unicode_and_the_suffix() {
    let mut composer = draft("猫 !");
    composer.handle_key_event(KeyCode::Left.into());
    for ch in ":wave".chars() {
        composer.handle_key_event(KeyCode::Char(ch).into());
    }
    composer.handle_key_event(KeyCode::Enter.into());
    assert_eq!(composer.current_text(), "猫 👋!");
    composer.handle_key_event(KeyCode::Backspace.into());
    assert_eq!(composer.current_text(), "猫 !");
}

#[test]
fn ag_emoji_escape_and_paste_preserve_literal_colons() {
    for text in ["Vec::new()", "https://example.com", "12:30", "done:", "::"] {
        assert!(!draft(text).popup_active(), "{text}");
    }
    let mut composer = draft(":wave");
    composer.handle_key_event(KeyCode::Esc.into());
    assert!(!composer.popup_active());
    assert_eq!(composer.current_text(), ":wave");
    composer.handle_paste(" :wave".into());
    assert!(!composer.popup_active());
    assert!(matches!(
        composer.handle_key_event(KeyCode::Enter.into()).0,
        InputResult::Submitted {text, ..} if text == ":wave :wave"
    ));
}

#[test]
fn ag_emoji_popup_aligns_with_the_colon_and_stays_on_screen() {
    let composer = draft("Look :");
    for width in [80, 18] {
        let area = Rect::new(2, 1, width, composer.desired_height(width));
        let mut buffer = Buffer::empty(area);
        composer.render(area, &mut buffer);
        let (cursor, y) = composer.cursor_pos(area).unwrap();
        let expected = (cursor - 1).min(area.right().saturating_sub(MAX_WIDTH).max(area.x));
        assert!((area.y..y).any(|row| buffer[(expected + 1, row)].symbol() == "👍"));
    }
}
