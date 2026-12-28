//! [ag] Exercise recovery decisions against persisted turn events.

use super::*;
use pretty_assertions::assert_eq;
use serde_json::json;

fn event(payload: serde_json::Value) -> RolloutItem {
    serde_json::from_value(json!({"type":"event_msg", "payload":payload})).expect("turn event")
}

#[test]
fn ag_recovery_checks_latest_turn_before_submission() {
    let mut history = vec![event(json!({"type":"task_started","turn_id":"first"}))];
    assert_eq!(unfinished_turn(&history, "first"), Ok(0));
    history.push(event(json!({"type":"task_complete","turn_id":"first"})));
    assert_eq!(
        unfinished_turn(&history, "first"),
        Err(RecoveryOutcome::Completed)
    );
    history.push(event(json!({"type":"task_started","turn_id":"second"})));
    assert_eq!(
        unfinished_turn(&history, "first"),
        Err(RecoveryOutcome::Superseded)
    );
    history.push(event(
        json!({"type":"turn_aborted","reason":"interrupted","turn_id":"second"}),
    ));
    assert_eq!(
        unfinished_turn(&history, "second"),
        Err(RecoveryOutcome::UserInterrupted)
    );
}

#[tokio::test(start_paused = true)]
async fn ag_recovery_rechecks_user_interruption_on_retry() {
    let mut history = vec![event(json!({"type":"task_started","turn_id":"first"}))];
    let mut attempts = 0;
    let outcome = retry_recovery(
        || {
            attempts += 1;
            let result = unfinished_turn(&history, "first");
            history.push(event(json!({"type":"turn_aborted","reason":"interrupted"})));
            std::future::ready(result.err().unwrap_or(RecoveryOutcome::RetryableFailure))
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
    )
    .await;
    assert_eq!(outcome, RecoveryOutcome::UserInterrupted);
    assert_eq!(attempts, 2);
}

#[test]
fn ag_declined_update_recovery_records_update_interruption_notice() {
    let update_turn = InterruptedTurn {
        turn_id: "first".into(),
        client_turn_id: None,
        output_schema: None,
        service_tier: None,
        cyber_access_program: None,
        local_environment: None,
        upgrade: Some(UpgradeContext {
            update_id: "10-20".into(),
            thread_id: "thread".into(),
            settings: serde_json::Value::Null,
            operations: Vec::new(),
            children: Vec::new(),
        }),
    };
    let plain_turn = InterruptedTurn {
        upgrade: None,
        ..update_turn.clone()
    };
    assert!(should_record_declined_interruption(
        &RecoveryOutcome::Ineligible,
        &update_turn
    ));
    assert!(should_record_declined_interruption(
        &RecoveryOutcome::PermanentFailure,
        &update_turn
    ));
    assert!(!should_record_declined_interruption(
        &RecoveryOutcome::UserInterrupted,
        &update_turn
    ));
    assert!(!should_record_declined_interruption(
        &RecoveryOutcome::Completed,
        &update_turn
    ));
    assert!(!should_record_declined_interruption(
        &RecoveryOutcome::Ineligible,
        &plain_turn
    ));
}

#[tokio::test(start_paused = true)]
async fn ag_recovery_stops_retrying_after_success() {
    let mut attempts = 0;
    let result = retry_recovery(
        || {
            attempts += 1;
            std::future::ready(if attempts == 1 {
                RecoveryOutcome::RetryableFailure
            } else {
                RecoveryOutcome::Started {
                    turn_id: "second".into(),
                }
            })
        },
        |outcome| *outcome == RecoveryOutcome::RetryableFailure,
    )
    .await;
    assert_eq!(
        result,
        RecoveryOutcome::Started {
            turn_id: "second".into()
        }
    );
    assert_eq!(attempts, 2);
}
