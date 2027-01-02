use super::*;

#[tokio::test]
async fn ag_restart_requests_only_a_cli_restart_during_a_turn() {
    for side in [false, true] {
        let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
        chat.thread_id = Some(ThreadId::new());
        chat.set_side_conversation_active(side);
        chat.bottom_pane.set_task_running(true);
        chat.bottom_pane
            .set_composer_text("/restart".into(), vec![], vec![]);
        chat.handle_key_event(crossterm::event::KeyCode::Enter.into());
        let mut requests = 0;
        while let Ok(event) = events.try_recv() {
            match event {
                AppEvent::RestartCli => requests += 1,
                AppEvent::ConfirmDaemonRestart | AppEvent::RunDaemonRestart => {
                    panic!("unexpected daemon restart")
                }
                _ => {}
            }
        }
        assert_eq!(requests, 1);
        assert!(ops.try_recv().is_err());
    }
}
