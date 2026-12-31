use super::*;

#[test]
fn ag_drafts_reserve_plain_queue_shortcuts_and_restricted_input_hides_them() {
    let actions = QueueActions {
        take_back: true,
        send_now: true,
        edit_last: true,
    };
    let empty = actions.shortcuts(true, false);
    assert!(empty.edit_last);
    assert_eq!(empty.send_now, Some(SendKey::Enter));
    let with_draft = actions.shortcuts(false, false);
    assert!(!with_draft.edit_last);
    assert!(with_draft.take_back);
    assert_eq!(with_draft.send_now, Some(SendKey::Configured));
    assert_eq!(actions.shortcuts(true, true), Shortcuts::default());
}

#[test]
fn ag_mcp_refresh_preserves_an_explicit_search_and_ignores_an_empty_inherited_query() {
    for menu in ["mcp-servers", "mcp-server"] {
        let mut query = None;
        refresh_search(menu, true, &mut query, || Some(""));
        assert_eq!(query, None);
        refresh_search(menu, true, &mut query, || Some("tools"));
        assert_eq!(query.as_deref(), Some("tools"));
        refresh_search(menu, true, &mut query, || Some("other"));
        assert_eq!(query.as_deref(), Some("tools"));
    }
    let mut query = None;
    refresh_search("models", true, &mut query, || Some(""));
    assert_eq!(query.as_deref(), Some(""));
}
