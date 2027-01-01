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

#[test]
fn ag_permission_edits_preserve_pairs_and_invalid_edits_leave_the_list_intact()
-> color_eyre::Result<()> {
    let target = Target {
        provider: "work".into(),
        model: "main".into(),
    };
    let mut draft = Draft {
        index: None,
        enter: None,
        coordinator: target.clone(),
        subagent: None,
    };
    let mut config = Delegation::default();
    assert!(draft.clone().save(&config).is_err());
    draft.subagent = Some(target.clone());
    let (edit, pair) = draft.clone().save(&config)?;
    edit.apply(&mut config);
    let access = codex_protocol::delegation::CoordinationLevel::Review.suggested();
    Edit::Access(access).apply(&mut config);
    draft.index = Some(1);
    assert!(draft.save(&config).is_err());
    assert!(Edit::reorder(&config, 0, Some(1)).is_err());
    assert_eq!(config.access, access);
    assert_eq!(config.pairs, [pair.clone()]);
    let previous = select_pair(
        pair.clone(),
        target.clone(),
        Some(ReasoningEffort::High),
        ModeKind::Default,
        None,
    );
    let next = select_pair(
        pair,
        Target {
            provider: "other".into(),
            model: "next".into(),
        },
        None,
        ModeKind::Delegation,
        Some(&previous),
    );
    assert_eq!(next.previous, target);
    assert_eq!(next.effort, Some(ReasoningEffort::High));
    Ok(())
}
