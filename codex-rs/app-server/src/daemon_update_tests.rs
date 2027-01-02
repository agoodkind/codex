// [ag] Drive the scheduled restart and client responses without a live daemon.
use super::*;
use crate::outgoing_message::OutgoingEnvelope;
use crate::outgoing_message::OutgoingMessage;
use codex_app_server_protocol::ApplyPatchApprovalParams;
use codex_app_server_protocol::ServerRequestPayload;
use codex_extension_api::TurnStartAdmission;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc;

#[tokio::test(start_paused = true)]
async fn ag_update_retirement_waits_for_writes_but_bounds_a_stalled_terminal() {
    let (tx, mut messages) = mpsc::channel(2);
    let outgoing =
        OutgoingMessageSender::new(tx, codex_analytics::AnalyticsEventsClient::disabled());
    let mut retirement = Box::pin(notify_retirement(
        &outgoing,
        vec![ConnectionId(1), ConnectionId(2)],
    ));
    assert!(futures::poll!(&mut retirement).is_pending());
    let mut receipts = Vec::new();
    for _ in 0..2 {
        let OutgoingEnvelope::ToConnection {
            message: OutgoingMessage::AppServerNotification(notice),
            write_complete_tx: Some(receipt),
            ..
        } = messages.try_recv().unwrap()
        else {
            panic!("Expected an update notification");
        };
        assert!(
            matches!(notice.notification, ServerNotification::DaemonUpdateStatusChanged(status) if status.updating)
        );
        receipts.push(receipt);
    }
    receipts.pop().unwrap().send(()).unwrap();
    assert!(futures::poll!(&mut retirement).is_pending());
    tokio::time::advance(Duration::from_millis(150)).await;
    assert!(futures::poll!(&mut retirement).is_ready());
}

#[tokio::test]
async fn ag_update_waits_for_turns_and_replies_before_restart() {
    let (tx, mut messages) = mpsc::channel(4);
    let outgoing = Arc::new(OutgoingMessageSender::new(
        tx,
        codex_analytics::AnalyticsEventsClient::disabled(),
    ));
    let admission = TurnAdmission::default();
    let permit = admission.admit().unwrap();
    let (turns, running) = watch::channel(0);
    let (ready, mut drained) = oneshot::channel();
    let (confirm, acknowledged) = oneshot::channel();
    let clients = [ConnectionId(1), ConnectionId(2)];
    let mut update = start(
        &admission,
        running,
        outgoing.clone(),
        clients.to_vec(),
        async {},
        ready,
        acknowledged,
    )
    .unwrap();

    assert!(futures::poll!(&mut update).is_pending());
    for client in clients {
        let OutgoingEnvelope::ToConnection {
            connection_id,
            message: OutgoingMessage::AppServerNotification(notice),
            write_complete_tx: Some(receipt),
        } = messages.try_recv().unwrap()
        else {
            panic!("Expected a daemon update notice");
        };
        assert_eq!(connection_id, client);
        assert!(
            matches!(notice.notification, ServerNotification::DaemonUpdateStatusChanged(update) if update.updating)
        );
        receipt.send(()).unwrap();
    }
    assert!(futures::poll!(&mut update).is_pending());
    assert_eq!(
        admission.admit().err().unwrap().data,
        Some(serde_json::json!({"reason": "serverUpdating"}))
    );
    assert!(admission.admit_turn_start().is_none());
    drop(admission.admit_during_update().unwrap());
    assert!(matches!(
        drained.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));

    turns.send_replace(1);
    drop(permit);
    assert!(futures::poll!(&mut update).is_pending());
    assert!(matches!(
        drained.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    let (id, reply) = outgoing
        .send_request(ServerRequestPayload::ApplyPatchApproval(
            ApplyPatchApprovalParams {
                conversation_id: ThreadId::new(),
                call_id: "approval".into(),
                file_changes: Default::default(),
                reason: None,
                grant_root: None,
            },
        ))
        .await;
    turns.send_replace(0);
    assert!(futures::poll!(&mut update).is_pending());
    assert!(matches!(
        drained.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    let answer = serde_json::json!({"decision":"approved"});
    outgoing
        .notify_client_response(clients[0], id, answer.clone())
        .await;
    assert_eq!(reply.await.unwrap(), Ok(answer));
    assert!(futures::poll!(&mut update).is_pending());
    drained.try_recv().unwrap();
    assert!(admission.admit_during_update().is_err());
    confirm.send(()).unwrap();
    assert!(update.await);
    assert!(admission.admit().is_err());
}

#[tokio::test]
async fn ag_rollback_accepts_input_until_the_private_daemon_is_idle() {
    let (tx, _messages) = mpsc::channel(1);
    let admission = TurnAdmission::default();
    let (turns, running) = watch::channel(1);
    let (ready, mut drained) = oneshot::channel();
    let (confirm, acknowledged) = oneshot::channel();
    let update = return_chats(
        admission.clone(),
        running,
        Arc::new(OutgoingMessageSender::new(
            tx,
            codex_analytics::AnalyticsEventsClient::disabled(),
        )),
        Vec::new(),
        async {},
        ready,
        acknowledged,
    );
    tokio::pin!(update);
    assert!(futures::poll!(&mut update).is_pending());
    let permit = admission.admit_user_turn_start(ThreadId::new()).unwrap();
    turns.send_replace(0);
    assert!(futures::poll!(&mut update).is_pending());
    assert!(matches!(
        drained.try_recv(),
        Err(oneshot::error::TryRecvError::Empty)
    ));
    drop(permit);
    assert!(futures::poll!(&mut update).is_pending());
    drained.try_recv().unwrap();
    assert!(admission.admit_during_update().is_err());
    confirm.send(()).unwrap();
    assert!(update.await);
}

#[tokio::test]
async fn ag_update_cancellation_restores_admission_and_clears_the_notice() {
    for active_turns in [0, 1] {
        let (tx, mut messages) = mpsc::channel(1);
        let outgoing = Arc::new(OutgoingMessageSender::new(
            tx,
            codex_analytics::AnalyticsEventsClient::disabled(),
        ));
        let admission = TurnAdmission::default();
        let resumed = admission.admission_updates().unwrap();
        let (_turns, running) = watch::channel(active_turns);
        let (ready, mut drained) = oneshot::channel();
        let (confirm, acknowledged) = oneshot::channel();
        let mut update = start(
            &admission,
            running,
            outgoing,
            Vec::new(),
            async {},
            ready,
            acknowledged,
        )
        .unwrap();
        assert!(futures::poll!(&mut update).is_pending());
        assert_eq!(drained.try_recv().is_ok(), active_turns == 0);
        drop(confirm);
        assert!(!update.await);
        assert!(admission.admit_turn_start().is_some());
        assert!(resumed.has_changed().unwrap());
        let OutgoingEnvelope::Broadcast {
            message: OutgoingMessage::AppServerNotification(notice),
        } = messages.try_recv().unwrap()
        else {
            panic!("Expected a cancellation notice");
        };
        assert!(
            matches!(notice.notification, ServerNotification::DaemonUpdateStatusChanged(update) if !update.updating)
        );
    }
}
