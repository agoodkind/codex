use super::*;
use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
use crate::chatwidget::user_messages::UserMessage;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_offline_chat_restores_drafts_and_dispatches_messages_in_order() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let thread = ThreadId::new();
    let path = codex_offline_input::path(home.path(), "reader", "team", thread);
    {
        let (mut chat, _tx, _events, mut ops) = make_chatwidget_manual_with_sender().await;
        chat.thread_id = Some(thread);
        chat.show_workspace_status(WorkspaceStatus::Waiting);
        for text in ["first", "second"] {
            chat.submit_user_message(UserMessage::from(text));
        }
        assert!(!chat.maybe_send_next_queued_input());
        assert!(ops.try_recv().is_err());
        chat.apply_external_edit("unfinished".into());
        let saved = chat.capture_restart_input(Vec::new())?.unwrap();
        let mut store = Store::open(path.clone())?;
        store.save(saved)?;
        assert!(Store::open(path.clone()).is_err());
        for (user, workspace) in [("other", "team"), ("reader", "other")] {
            let other = codex_offline_input::path(home.path(), user, workspace, thread);
            assert!(!other.try_exists()?);
        }
    }
    let (mut chat, _tx, _events, mut ops) = make_chatwidget_manual_with_sender().await;
    chat.thread_id = Some(thread);
    let stored = Store::open(path.clone())?;
    chat.show_workspace_status(WorkspaceStatus::Waiting);
    chat.restore_restart_input(stored.input().cloned().unwrap())?;
    chat.fork.offline.store = Some(stored);
    assert_eq!(chat.queued_user_message_texts(), ["first", "second"]);
    assert_eq!(chat.composer_draft_snapshot().text, "unfinished");
    chat.show_workspace_status(WorkspaceStatus::Failed("Sign in again.".into()));
    assert!(!chat.maybe_send_next_queued_input());
    assert!(ops.try_recv().is_err());
    chat.show_workspace_status(WorkspaceStatus::Ready);
    assert!(chat.maybe_send_next_queued_input());
    assert_eq!(chat.queued_user_message_texts(), ["second"]);
    assert!(!chat.maybe_send_next_queued_input());
    drop(chat);
    let mut store = Store::open(path.clone())?;
    let mut saved = store.input().cloned().unwrap();
    assert!(saved.state.has_unconfirmed_messages());
    let receipt = saved.state.queued_user_messages[0]
        .unconfirmed_user_message_id()
        .unwrap()
        .to_owned();
    saved.state.reconcile_confirmed_messages(&[receipt]);
    assert_eq!(saved.state.queued_user_messages.len(), 1);
    assert_eq!(saved.state.queued_user_messages[0].text, "second");
    store.clear()?;
    assert!(!path.try_exists()?);
    Ok(())
}

#[tokio::test]
async fn ag_offline_queue_excludes_the_active_composer_and_turn() {
    let (mut chat, _tx, _events, _ops) = make_chatwidget_manual_with_sender().await;
    chat.thread_id = Some(ThreadId::new());
    chat.show_workspace_status(WorkspaceStatus::Waiting);
    chat.submit_user_message(UserMessage::from("queued"));
    chat.apply_external_edit("draft".into());
    let mut state = chat.capture_thread_input_state().unwrap();
    assert!(state.composer.is_some());
    state.user_turn_pending_start = true;
    state.safety_buffering_prompt = Some(UserMessage::from("pending"));
    let saved = persistence::queue(state);
    assert_eq!(saved.queued_user_messages[0].text, "queued");
    assert!(saved.composer.is_none());
    assert!(!saved.user_turn_pending_start);
    assert!(saved.safety_buffering_prompt.is_none());
}
