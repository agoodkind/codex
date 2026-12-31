use super::*;
use serde_json::json;

fn started(id: &str, root: &str, trigger: &str) -> RolloutItem {
    serde_json::from_value(json!({
        "type":"event_msg",
        "payload":{
            "type":"task_started", "turn_id":id, "root_turn_id":root,
            "turn_attribution":{"turn_id":id, "root_turn_id":root, "turn_trigger":trigger}
        }
    }))
    .expect("saved turn start")
}

#[test]
fn ag_independent_work_counts_previous_follow_up_across_updates() {
    let mut history = vec![
        started("a", "a", "user"),
        started("b", "a", "daemon_recovery"),
    ];
    assert!(eligible(&history, "a", "b"));
    assert!(!eligible(&history, "a", "a"));
    history.push(started("c", "a", TRIGGER));
    assert!(!eligible(&history, "a", "c"));
    history.push(started("d", "a", "daemon_recovery"));
    assert!(!eligible(&history, "a", "d"));
    history.push(started("e", "e", "user"));
    assert!(eligible(&history, "e", "e"));
}
