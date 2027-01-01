use super::RestartInput;
use crate::app_event::AppEvent;
use crate::chatwidget::ThreadInputStateRestoreMode;
use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
use crate::chatwidget::user_messages::UserMessage;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_unreadable_preferences_do_not_block_pending_input() -> anyhow::Result<()> {
    let (mut chat, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    chat.apply_external_edit("Unsent draft".into());
    let mut state = chat.capture_thread_input_state().unwrap();
    state.user_turn_pending_start = true;
    state.pending_user_message_client_id = Some("receipt".into());
    state.safety_buffering_prompt = Some(UserMessage::from("waiting"));
    let saved = chat.snapshot_parked(&state)?.unwrap();
    let mut data = serde_json::to_value(saved)?;
    data["state"]["effort_before_persistent"] = serde_json::json!({"future": "high"});
    data["state"]["status_surface_overrides"] = serde_json::json!(false);
    data["coordinated_efforts"] = serde_json::json!([42]);
    let input: RestartInput = serde_json::from_value(data.clone())?;
    assert_eq!(serde_json::to_value(&input)?, data);
    let (mut resumed, _sender, mut events, _ops) = make_chatwidget_manual_with_sender().await;
    let restored = resumed.restore_parked(input)?;
    assert_eq!(restored.composer.unwrap().text, "Unsent draft");
    assert_eq!(
        restored.queued_user_messages[0].unconfirmed_user_message_id(),
        Some("receipt")
    );
    let mut warnings = String::new();
    while let Ok(event) = events.try_recv() {
        if let AppEvent::InsertHistoryCell(cell) = event {
            for warning in cell.warning_entries() {
                warnings.push_str(&warning.details);
                warnings.push('\n');
            }
        }
    }
    assert!(
        warnings.contains("reasoning effort preferences"),
        "{warnings}"
    );
    assert!(warnings.contains("status line"), "{warnings}");
    assert!(warnings.contains("Delegation"), "{warnings}");
    data["state"]["queued_user_messages"] = serde_json::json!(false);
    assert!(serde_json::from_value::<RestartInput>(data).is_err());
    Ok(())
}

#[tokio::test]
async fn ag_restart_recovers_drafts_when_only_the_cursor_is_unreadable() -> anyhow::Result<()> {
    let (mut original, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    let draft = "Review the café notes";
    original.apply_external_edit(draft.into());
    let state = original.capture_thread_input_state().unwrap();
    let parked = original.snapshot_parked(&state)?.unwrap();
    let active = original.capture_restart_input(Vec::new())?.unwrap();

    let mut active = serde_json::to_value(active)?;
    active["draft"]["cursor"] = serde_json::json!("unsupported cursor");
    let (mut resumed, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    resumed.restore_restart_input(serde_json::from_value(active)?)?;
    let restored = resumed.composer_draft_snapshot();
    assert_eq!(restored.text, draft);
    assert_eq!(restored.cursor, draft.len());

    let mut parked = serde_json::to_value(parked)?;
    parked["state"]["composer"]["cursor"] = serde_json::json!({"line": 0, "column": 1});
    let (mut resumed, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    let restored = resumed.restore_parked(serde_json::from_value(parked)?)?;
    resumed.restore_thread_input_state(
        Some(restored),
        ThreadInputStateRestoreMode {
            preserve_in_flight_turn: true,
        },
    );
    assert_eq!(resumed.composer_draft_snapshot().text, draft);

    let stash_key = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    original.handle_key_event(stash_key);
    let stashed = original.capture_restart_input(Vec::new())?.unwrap();
    let mut stashed = serde_json::to_value(stashed)?;
    stashed["state"]["stashed_draft"]["cursor"] = serde_json::json!(-1);
    let (mut resumed, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    resumed.restore_restart_input(serde_json::from_value(stashed)?)?;
    assert!(resumed.composer_is_empty());
    resumed.handle_key_event(stash_key);
    let restored = resumed.composer_draft_snapshot();
    assert_eq!(restored.text, draft);
    assert_eq!(restored.cursor, draft.len());
    Ok(())
}

#[tokio::test]
async fn ag_restart_rejects_missing_or_unreadable_delivery_metadata() -> anyhow::Result<()> {
    let (mut original, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    let mut state = original.capture_thread_input_state().unwrap();
    state.user_turn_pending_start = true;
    state.pending_user_message_client_id = Some("receipt".into());
    state.safety_buffering_prompt = Some(UserMessage::from("Already submitted"));
    let saved = original.snapshot_parked(&state)?.unwrap();
    let data = serde_json::to_value(saved)?;
    for delivery in [
        None,
        Some(serde_json::json!({"Unconfirmed": {"receipt": "receipt"}})),
        Some(serde_json::json!({"HeldSteer": {"client_id": "receipt"}})),
    ] {
        let mut damaged = data.clone();
        let message = damaged["state"]["queued_user_messages"][0]
            .as_object_mut()
            .unwrap();
        if let Some(delivery) = delivery {
            message.insert("delivery".into(), delivery);
        } else {
            message.remove("delivery");
        }
        assert!(serde_json::from_value::<RestartInput>(damaged).is_err());
    }

    let (mut resumed, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    let mut restored = resumed.restore_parked(serde_json::from_value(data)?)?;
    assert!(restored.has_unconfirmed_messages());
    restored.reconcile_confirmed_messages(&[String::from("receipt")]);
    assert!(restored.queued_user_messages.is_empty());
    Ok(())
}
