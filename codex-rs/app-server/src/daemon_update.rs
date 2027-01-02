//! [ag] Pause new turns while the managed daemon waits for a scheduled update.

use crate::outgoing_message::ConnectionId;
use crate::outgoing_message::OutgoingMessageSender;
use crate::turn_admission::TurnAdmission;
use crate::turn_admission::TurnAdmissionPause;
use codex_app_server_protocol::DaemonUpdateStatusChangedNotification;
use codex_app_server_protocol::ServerNotification;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::sync::watch;

pub(crate) fn status(updating: bool) -> ServerNotification {
    ServerNotification::DaemonUpdateStatusChanged(DaemonUpdateStatusChangedNotification {
        updating,
    })
}

// Wait for client writes even when the daemon starts out idle. A stalled
// connection must not prevent a restart after active work finishes.
async fn notify(outgoing: &OutgoingMessageSender, clients: Vec<ConnectionId>) {
    let writes = clients
        .into_iter()
        .map(|id| outgoing.send_server_notification_to_connection_and_wait(id, status(true)));
    if tokio::time::timeout(Duration::from_secs(2), futures::future::join_all(writes))
        .await
        .is_err()
    {
        tracing::warn!("Timed out sending the daemon update notice");
    }
}

// The updater allows 600 ms for retirement. Reserve most of that for saving approvals.
pub(super) async fn notify_retirement(
    outgoing: &OutgoingMessageSender,
    clients: Vec<ConnectionId>,
) {
    if tokio::time::timeout(Duration::from_millis(150), notify(outgoing, clients))
        .await
        .is_err()
    {
        tracing::warn!("Timed out writing the retirement notice");
    }
}

async fn drain(
    pause: &TurnAdmissionPause,
    mut active: watch::Receiver<usize>,
    mut running: watch::Receiver<usize>,
    outgoing: &OutgoingMessageSender,
    clients: Vec<ConnectionId>,
    check_threads: impl Future<Output = ()>,
) -> bool {
    notify(outgoing, clients).await;
    let mut check_threads = Some(check_threads);
    loop {
        // A turn can start before its submission releases the admission permit.
        if active.wait_for(|count| *count == 0).await.is_err()
            || running.wait_for(|count| *count == 0).await.is_err()
        {
            return false;
        }
        if let Some(check) = check_threads.take() {
            check.await;
        }
        outgoing.wait_for_replies().await;
        if *running.borrow() == 0 && pause.reserve_restart() {
            return true;
        }
    }
}

// [ag] A private daemon still owns editable chats during rollback. Keep accepting
// their requests until the last active turn finishes, then seal normal admission.
pub(crate) async fn return_chats(
    admission: TurnAdmission,
    mut running: watch::Receiver<usize>,
    outgoing: Arc<OutgoingMessageSender>,
    clients: Vec<ConnectionId>,
    check_threads: impl Future<Output = ()> + Send + 'static,
    mut ready: oneshot::Sender<()>,
    mut acknowledged: oneshot::Receiver<()>,
) -> bool {
    notify(&outgoing, clients).await;
    let idle = tokio::select! {
        _ = ready.closed() => false,
        _ = &mut acknowledged => false,
        state = running.wait_for(|count| *count == 0) => state.is_ok(),
    };
    if idle
        && let Some(update) = start(
            &admission,
            running,
            Arc::clone(&outgoing),
            Vec::new(),
            check_threads,
            ready,
            acknowledged,
        )
    {
        return update.await;
    }
    outgoing.send_server_notification(status(false)).await;
    false
}

pub(crate) fn start(
    admission: &TurnAdmission,
    running: watch::Receiver<usize>,
    outgoing: Arc<OutgoingMessageSender>,
    clients: Vec<ConnectionId>,
    check_threads: impl Future<Output = ()> + Send + 'static,
    mut ready: oneshot::Sender<()>,
    mut acknowledged: oneshot::Receiver<()>,
) -> Option<futures::future::BoxFuture<'static, bool>> {
    let pause = admission.pause_for_update()?;
    let active = admission.subscribe_active();
    let admission = admission.clone();
    Some(Box::pin(async move {
        let drained = tokio::select! {
            _ = ready.closed() => false,
            _ = &mut acknowledged => false,
            result = drain(&pause, active, running, &outgoing, clients, check_threads) => result,
        };
        if drained && ready.send(()).is_ok() && acknowledged.await.is_ok() {
            // Seal admission before releasing the pause. Only cancellation wakes queued work.
            admission.begin_drain();
            return true;
        }
        drop(pause);
        outgoing.send_server_notification(status(false)).await;
        false
    }))
}

#[cfg(test)]
#[path = "daemon_update_tests.rs"]
mod tests;
