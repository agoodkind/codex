use super::super::DISABLED_INSTRUCTIONS;
use super::super::ENABLED_INSTRUCTIONS;
use super::super::git_attribution_world_state_section;
use super::DEFAULT_TRAILER;
use codex_extension_api::PreviousWorldStateSection;
use codex_extension_api::input_text;
use codex_model_provider::GitCoAuthor;
use serde_json::Value;

#[test]
fn ag_git_attribution_refreshes_retained_instructions_after_compaction() {
    let author = GitCoAuthor::try_from("Helper <helper@example.org>".to_string()).unwrap();
    let section = git_attribution_world_state_section(true, Some(&author));
    let legacy = Value::Bool(true);
    let (saved, update) = section.render_diff(PreviousWorldStateSection::Known(&legacy));
    let expected = ENABLED_INSTRUCTIONS.replace(
        DEFAULT_TRAILER,
        "Co-authored-by: Helper <helper@example.org>",
    );
    assert_eq!(update.unwrap().body(), &input_text(&expected));
    let saved = saved.unwrap();
    let retained = format!("<git_attribution>{expected}</git_attribution>");
    let stale = format!("<git_attribution>{ENABLED_INSTRUCTIONS}</git_attribution>");
    assert!(section.matches_retained_fragment("developer", &retained));
    assert!(!section.matches_retained_fragment("developer", &stale));
    assert!(
        section
            .render_diff(PreviousWorldStateSection::Known(&saved))
            .1
            .is_none()
    );
    let (_, restored) = section.render_diff(PreviousWorldStateSection::Absent);
    assert_eq!(restored.unwrap().body(), &input_text(expected));

    let disabled = git_attribution_world_state_section(false, Some(&author));
    assert!(disabled.matches_legacy_fragment("developer", &retained));
    let (_, update) = disabled.render_diff(PreviousWorldStateSection::Known(&saved));
    assert_eq!(update.unwrap().body(), &input_text(DISABLED_INSTRUCTIONS));
}
