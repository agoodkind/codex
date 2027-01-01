use super::*;

#[tokio::test]
async fn ag_delegation_keeps_the_goal_visible() {
    let (mut chat, _rx, _ops) = make_chatwidget_manual(None).await;
    chat.set_feature_enabled(Feature::Goals, true);
    chat.local_settings.tui.status_line = Some(vec!["model-name".into()]);
    chat.refresh_status_line();
    let goal = test_thread_goal(
        codex_app_server_protocol::ThreadGoalStatus::Active,
        Some(50_000),
        40_000,
    );
    chat.on_thread_goal_updated(goal, None);
    for mode in ModeKind::DELEGATION_MODES {
        let mask = crate::collaboration_modes::mask_for_kind(&chat.model_catalog, mode).unwrap();
        chat.set_collaboration_mask(mask);
        for width in [80, 160] {
            let text = render_bottom_popup(&chat, width);
            assert!(text.contains("Delegation"), "{text}");
            assert!(text.contains("Pursuing goal (40K / 50K)"), "{text}");
        }
    }
}
