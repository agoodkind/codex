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

#[test]
fn ag_model_picker_selection_requires_the_original_catalog_and_conversation() {
    let scope = crate::PickerScope {
        backend: 1,
        thread: Some(2),
        provider_revision: 3,
    };
    assert!(scope.accepts(1, Some(2), false, 3));
    assert!(!scope.accepts(2, Some(2), false, 3));
    assert!(!scope.accepts(1, Some(3), false, 3));
    assert!(!scope.accepts(1, Some(2), true, 3));
    assert!(!scope.accepts(1, Some(2), false, 4));
}

#[test]
fn ag_display_settings_cross_backends_but_other_preferences_stay_local() {
    use crate::Page;
    use crate::ViewPreference;

    assert!(matches!(
        Page::AgentReactions.view_preference(Some(1), 2),
        ViewPreference::Reactions
    ));
    assert!(matches!(
        Page::InlineReasoning.view_preference(Some(1), 2),
        ViewPreference::Reasoning
    ));
    assert!(matches!(
        Page::SuggestionModel.view_preference(Some(1), 2),
        ViewPreference::Skip
    ));
    assert!(matches!(
        Page::SuggestionModel.view_preference(None, 2),
        ViewPreference::Backend
    ));
}
