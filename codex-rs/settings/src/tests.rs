use super::*;
use codex_config::types::Tui;

#[test]
fn ag_compaction_and_hooks_validate_input_before_writing() {
    let tui = Tui::default();
    let Ok(PreferenceEdit::Server(Some(value))) =
        preference_edit(&tui, Page::Compaction, Some(" 32% "), false)
    else {
        panic!("Expected a percentage for server compaction");
    };
    assert_eq!(value, serde_json::json!(32));
    assert!(preference_edit(&tui, Page::Compaction, Some("100"), false).is_err());
    assert!(preference_edit(&tui, Page::Hooks, Some("NAME=value"), false).is_err());
}

#[test]
fn ag_menu_selects_the_configured_accept_key() {
    let mut tui = Tui::default();
    tui.suggestions.accept_key = TuiPromptSuggestionKey::Space;
    let view = menu(Page::AcceptKey, &tui, QuestionMode::Wait, 0);
    let item = &view.items[view.initial_selected_idx.expect("selected acceptance key")];
    assert_eq!(item.name, "Space");
    assert!(matches!(&item.event, Event::Save(Page::AcceptKey, Some(value)) if value == "space"));
}
