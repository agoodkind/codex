use super::RestartInput;
use crate::bottom_pane::QueuedInputAction;
use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
use crate::chatwidget::user_messages::QueuedUserMessage;
use crate::chatwidget::user_messages::UserMessage;
use crate::chatwidget::user_messages::UserMessageHistoryRecord;
use codex_protocol::config_types::ModeKind;
use codex_protocol::delegation::DelegationMode;
use codex_protocol::openai_models::ReasoningEffort;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_restart_restores_effort_after_leaving_delegation() -> anyhow::Result<()> {
    let (mut chat, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    chat.apply_external_edit("Unsent draft".into());
    for text in ["first", "second"] {
        chat.input_queue
            .queued_user_messages
            .push_back(QueuedUserMessage::new(
                UserMessage::from(text.to_owned()),
                QueuedInputAction::Literal,
            ));
        chat.input_queue
            .queued_user_message_history_records
            .push_back(UserMessageHistoryRecord::UserMessageText);
    }
    for mode in codex_protocol::config_types::TUI_VISIBLE_COLLABORATION_MODES {
        chat.effort_before_persistent
            .insert(mode, ReasoningEffort::Low);
    }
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
        assert_eq!(
            resumed
                .input_queue
                .queued_user_messages
                .iter()
                .map(|message| message.user_message.text.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"],
        );
        chat = resumed;
    }
    Ok(())
}
