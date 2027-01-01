use super::*;

#[test]
fn ag_missing_provider_requires_repair_without_selecting_another_account() {
    let target = Target {
        provider: "openai".into(),
        model: "main".into(),
    };
    let other = Target {
        provider: "removed".into(),
        model: "worker".into(),
    };
    let first = Pair {
        coordinator: target.clone(),
        subagent: other,
    };
    let second = Pair {
        coordinator: target.clone(),
        subagent: target.clone(),
    };
    let config = Delegation {
        pairs: vec![first.clone(), second.clone()],
        ..Default::default()
    };
    let mode = ModeKind::Delegation;
    let menu = list(
        &config,
        Some(&second),
        Some(Launch::Select(mode)),
        target,
        &["openai".into()],
        None,
    );
    assert_eq!(menu.initial_selected_idx, Some(1));
    let Event::Delegation(action) = &menu.items[0].event else {
        panic!("expected a pair action")
    };
    assert!(matches!(
        action.as_ref(),
        Action::Edit(Draft { index: Some(0), .. })
    ));
    let Event::Delegation(action) = &menu.items[1].event else {
        panic!("expected a pair action")
    };
    assert!(matches!(action.as_ref(),Action::Apply(_,pair) if pair==&second));
}
