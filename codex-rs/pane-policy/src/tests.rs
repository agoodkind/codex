use super::*;

#[test]
fn ag_drafts_reserve_plain_queue_shortcuts_and_restricted_input_hides_them() {
    let actions = QueueActions {
        take_back: true,
        send_now: true,
        steer: true,
        edit_last: true,
    };
    let empty = actions.shortcuts(true, false);
    assert!(empty.edit_last);
    assert!(empty.send_now);
    assert!(empty.steer);
    let with_draft = actions.shortcuts(false, false);
    assert!(!with_draft.edit_last);
    assert!(with_draft.take_back);
    assert!(with_draft.send_now);
    assert!(!with_draft.steer);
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

#[test]
fn ag_background_event_needs_its_own_backend_session() {
    let session = |owner| (owner == 1).then_some("background");
    assert_eq!(
        crate::event_session(Some(1), "displayed", session),
        Some("background")
    );
    assert_eq!(crate::event_session(Some(2), "displayed", session), None);
    assert_eq!(
        crate::event_session(None, "displayed", session),
        Some("displayed")
    );
}

#[test]
fn ag_parked_subscription_survives_missing_completion_but_replay_does_not() {
    use crate::ParkedNotification;

    assert!(matches!(
        crate::parked_notification(true, false, true, false, || true),
        ParkedNotification::Invalidate
    ));
    assert!(matches!(
        crate::parked_notification(false, false, true, false, || true),
        ParkedNotification::Release
    ));
    assert!(matches!(
        crate::parked_notification(false, false, false, false, || true),
        ParkedNotification::Retain
    ));
}
