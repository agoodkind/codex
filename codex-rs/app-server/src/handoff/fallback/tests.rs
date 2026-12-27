use super::*;
use pretty_assertions::assert_eq;

fn candidates(turn: &str, final_pass: bool) -> Candidates {
    Candidates {
        epoch: Epoch {
            source: 11,
            target: 12,
            generation: 1,
        },
        final_pass,
        inactive: BTreeSet::new(),
        turns: BTreeMap::from([(
            "chat".into(),
            InterruptedTurn {
                turn_id: turn.into(),
                client_turn_id: None,
                output_schema: None,
                service_tier: None,
                cyber_access_program: None,
                local_environment: None,
                upgrade: Some(UpgradeContext {
                    update_id: "11-12".into(),
                    thread_id: "chat".into(),
                    settings: serde_json::Value::Null,
                    operations: Vec::new(),
                    children: Vec::new(),
                }),
            },
        )]),
        interrupted_at_ms: None,
    }
}

#[test]
fn ag_recovery_rejects_late_and_misdirected_records() -> Result<()> {
    let mut staged = None;
    candidates("last", true).accept(&mut staged, 12)?;
    assert!(candidates("first", false).accept(&mut staged, 12).is_err());
    assert!(candidates("other", true).accept(&mut staged, 13).is_err());
    let mut saved = RecoverySnapshot::default();
    staged.unwrap().merge(&mut saved);
    assert_eq!(saved.loaded, ["chat".into()].into());
    assert_eq!(saved.interrupted["chat"].turn_id, "last");
    Ok(())
}

#[test]
fn ag_recovery_preserves_full_evidence_only_for_the_current_turn() {
    let mut saved = RecoverySnapshot::default();
    let mut full = candidates("first", false);
    full.turns
        .get_mut("chat")
        .unwrap()
        .upgrade
        .as_mut()
        .unwrap()
        .operations
        .push(serde_json::json!("command"));
    full.merge(&mut saved);
    candidates("first", true).merge(&mut saved);
    assert_eq!(saved.interrupted, full.turns);
    let next = candidates("next", true);
    next.merge(&mut saved);
    assert_eq!(saved.interrupted, next.turns);
    let mut finished = candidates("next", true);
    finished.turns.clear();
    finished.inactive.insert("chat".into());
    finished.merge(&mut saved);
    assert!(saved.interrupted.is_empty());
    assert!(saved.loaded.contains("chat"));
}

#[test]
fn ag_recovery_keeps_released_turn_until_ownership_confirmation() -> Result<()> {
    let mut pending = None;
    candidates("in-flight", false).accept(&mut pending, 12)?;
    let mut released = candidates("in-flight", true);
    released.turns.clear();
    released.accept(&mut pending, 12)?;
    let mut saved = RecoverySnapshot::default();
    pending.unwrap().merge(&mut saved);
    assert_eq!(saved.interrupted["chat"].turn_id, "in-flight");
    Ok(())
}
