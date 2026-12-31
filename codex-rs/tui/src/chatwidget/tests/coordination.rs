use super::*;

#[tokio::test]
async fn ag_coordination_remembers_the_choice_for_only_this_chat() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    let id = ThreadId::new();
    chat.thread_id = Some(id);
    chat.dispatch_command(SlashCommand::Coordination);
    chat.handle_key_event(KeyCode::Down.into());
    chat.handle_key_event(KeyCode::Enter.into());
    let mask = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::SelectCoordination { thread_id, mask } if thread_id == id => Some(mask),
            _ => None,
        })
        .expect("picker selection");
    chat.set_collaboration_mask_from_user_action(mask);
    assert_eq!(chat.active_mode_kind(), ModeKind::DelegationFiles);
    chat.cycle_collaboration_mode();
    assert_eq!(chat.active_mode_kind(), ModeKind::Default);
    chat.restore_coordination();
    chat.cycle_collaboration_mode();
    chat.cycle_collaboration_mode();
    assert_eq!(chat.active_mode_kind(), ModeKind::DelegationFiles);
    chat.thread_id = Some(ThreadId::new());
    chat.restore_coordination();
    assert_eq!(chat.coordination_choice(), ModeKind::Delegation);
}
