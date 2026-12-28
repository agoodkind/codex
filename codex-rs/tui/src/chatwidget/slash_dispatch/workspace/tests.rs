use super::SlashCommand;
use crate::app_event::AppEvent;
use crate::chatwidget::tests::helpers::drain_insert_history;
use crate::chatwidget::tests::helpers::make_chatwidget_manual_with_sender;
use crate::chatwidget::tests::helpers::render_bottom_popup;

#[tokio::test]
async fn ag_workspace_check_keeps_local_config_and_blocks_model_commands() {
    let (mut chat, _, mut events, _) = make_chatwidget_manual_with_sender().await;
    chat.set_workspace_pending_for_test(true);
    chat.dispatch_command(SlashCommand::Permissions);
    chat.dispatch_command_with_args(SlashCommand::Model, "test-model".into(), vec![]);
    let feedback = drain_insert_history(&mut events)
        .into_iter()
        .flatten()
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(feedback.contains("Try /permissions again"), "{feedback}");
    assert!(feedback.contains("Try /model again"), "{feedback}");

    chat.dispatch_command(SlashCommand::Config);
    let view = render_bottom_popup(&chat, 120);
    assert!(view.contains("Theme"), "{view}");
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppEvent::RefreshConfigReasoningSummary))
    );
}
