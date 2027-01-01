use super::*;

#[test]
fn ag_update_preserves_offline_drafts_modals_and_questions() {
    assert!(update_blocks_composer(true, false, false, false));
    assert!(!update_blocks_composer(true, true, false, false));
    assert!(!update_blocks_composer(true, false, true, false));
    assert!(!update_blocks_composer(true, false, false, true));
}

#[test]
fn ag_modal_and_selection_chords_precede_transcript_input() {
    let mut input = TranscriptInput {
        owned_screen: true,
        overlay: false,
        sidebar_chooser: false,
        modal_or_popup: true,
        selection_chord: false,
        workspace_center: false,
    };
    assert!(!input.owns_key(|| false, || true));
    input.modal_or_popup = false;
    assert!(input.owns_key(|| false, || true));
    input.selection_chord = true;
    assert!(!input.owns_key(|| true, || true));
}

#[test]
fn ag_escape_dismisses_suggestions_before_backtracking() {
    let mut key = ComposerEscape {
        side_chat: false,
        blocked: false,
        suggestion: true,
        shortcut_overlay: false,
        normal_mode: true,
        empty: true,
        vim_insert: false,
    };
    assert_eq!(key.action(), Escape::Forward);
    key.suggestion = false;
    assert_eq!(key.action(), Escape::Backtrack);
    key.side_chat = true;
    assert_eq!(key.action(), Escape::RejectSideChat);
}
