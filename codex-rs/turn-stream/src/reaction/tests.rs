use super::*;

#[test]
fn ag_user_reaction_preference_respects_patch_precedence() {
    assert!(!enabled(Some("false"), Some("true")));
    assert!(enabled(None, Some("true")));
    assert_eq!(target(true, true, Some("id")), Some("id"));
    assert_eq!(target(true, false, Some("id")), None);
    assert_eq!(target(true, true, Some("")), None);
}

#[test]
fn ag_only_successful_standalone_reaction_matches() {
    let mut response = Response::default();
    response.observe(true);
    response.observe(false);
    response.result(Some("call"), false);
    assert!(!response.matches("call"));
    response.result(Some("call"), true);
    assert!(response.matches("call"));
    assert!(!response.matches("other"));
    let mut mixed = Response::default();
    mixed.observe(false);
    mixed.observe(false);
    mixed.result(Some("call"), true);
    assert!(!mixed.matches("call"));
}

#[test]
fn ag_reaction_preference_removes_only_its_private_key() {
    let mut replacement = Some(std::collections::HashMap::from([(
        "reaction".to_string(),
        "true".to_string(),
    )]));
    let mut patch = Some(std::collections::HashMap::from([
        ("reaction".to_string(), "false".to_string()),
        ("client".to_string(), "terminal".to_string()),
    ]));
    assert!(!super::take_preference(
        "reaction",
        &mut replacement,
        &mut patch
    ));
    assert_eq!(replacement, None);
    assert_eq!(
        patch,
        Some(std::collections::HashMap::from([(
            "client".to_string(),
            "terminal".to_string(),
        )]))
    );
}
