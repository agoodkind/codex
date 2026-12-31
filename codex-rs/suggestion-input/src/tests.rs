use super::*;

#[test]
fn ag_auto_accepts_space_only_for_the_connected_mobile_owner() {
    let keys = SuggestionKeys::default();
    for (platform, state, expected) in [
        ("ios", "connected", true),
        ("android", "connected", true),
        ("macos", "connected", false),
        ("ios", "disconnected", false),
    ] {
        let session = serde_json::json!({
            "clients": [
                {"client_id": "other", "connection_state": "connected", "info": {"kind": "app", "platform": "ios"}},
                {"client_id": "owner", "connection_state": state, "info": {"kind": "app", "platform": platform}}
            ],
            "windows": [{"layers": [{"blocks": [
                {"block_id": "block:other", "owner": "other"},
                {"block_id": "block:current", "owner": "owner"}
            ]}]}]
        });
        keys.mobile.store(
            mobile_block_owner(&session, "block:current"),
            Ordering::Relaxed,
        );
        assert!(keys.accepts(AcceptKey::Tab));
        assert_eq!(keys.accepts(AcceptKey::Space), expected);
        assert!(!mobile_block_owner(&session, "block:missing"));
    }
}

#[test]
fn ag_stale_mobile_owner_cannot_enable_space_for_a_new_request() {
    let mut keys = SuggestionKeys::default();
    let first = keys.refresh("block:first").unwrap();
    let second = keys.refresh("block:second").unwrap();
    first.store(true, Ordering::Relaxed);
    assert!(!keys.accepts(AcceptKey::Space));
    second.store(true, Ordering::Relaxed);
    assert!(keys.accepts(AcceptKey::Space));
}

#[test]
fn ag_suggestion_repeat_guard_preserves_fresh_keystrokes() {
    let mut guard = RepeatGuard::default();
    guard.accept(AcceptKey::Tab);
    assert!(guard.suppress(Some(AcceptKey::Tab), false));
    guard.release(Some(AcceptKey::Right));
    assert!(guard.suppress(Some(AcceptKey::Tab), true));
    guard.release(Some(AcceptKey::Tab));
    assert!(!guard.suppress(Some(AcceptKey::Tab), false));

    for key in [AcceptKey::Right, AcceptKey::Space] {
        guard.accept(key);
        assert!(guard.suppress(Some(key), true));
        assert!(!guard.suppress(Some(key), false));
        assert!(!guard.suppress(Some(key), true));
        guard.accept(key);
        assert!(!guard.suppress(None, false));
        assert!(!guard.suppress(Some(key), true));
    }
}
