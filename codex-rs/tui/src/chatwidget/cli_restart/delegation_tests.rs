use super::RestartInput;
use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
use codex_protocol::config_types::ModeKind;
use codex_protocol::delegation::DelegationMode;
use codex_protocol::openai_models::ReasoningEffort;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_restart_restores_effort_after_leaving_delegation() -> anyhow::Result<()> {
    let (mut chat, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    chat.apply_external_edit("Unsent draft".into());
    for (pair, effort) in [
        (None, ReasoningEffort::High),
        (Some([1; 16]), ReasoningEffort::Medium),
    ] {
        let mode = ModeKind::Coordinated(DelegationMode {
            pair,
            ..Default::default()
        });
        chat.effort_before_persistent.insert(mode, effort);
    }
    chat.effort_before_persistent
        .insert(ModeKind::Default, ReasoningEffort::Low);
    let expected = chat.effort_before_persistent.clone();
    for _ in 0..2 {
        let active = chat.capture_restart_input(vec![])?.unwrap();
        let encoded = serde_json::to_string(&active)?;
        let saved = chat.capture_thread_input_state().unwrap();
        let parked = chat.snapshot_parked(&saved)?.unwrap();
        let parked: RestartInput = serde_json::from_str(&serde_json::to_string(&parked)?)?;
        assert_eq!(
            chat.restore_parked(parked)?.effort_before_persistent,
            expected
        );
        let (mut resumed, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
        resumed.restore_restart_input(serde_json::from_str(&encoded)?)?;
        assert_eq!(resumed.effort_before_persistent, expected);
        assert_eq!(resumed.composer_draft_snapshot().text, "Unsent draft");
        chat = resumed;
    }
    Ok(())
}
