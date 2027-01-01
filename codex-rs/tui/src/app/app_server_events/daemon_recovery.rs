//! [ag] The daemon can broadcast idle before it starts the continuation.
//! The terminal can process that broadcast after it replays the newer snapshot.

use super::*;

impl App {
    pub(super) async fn stale_recovery_event(
        &self,
        server: &AppServerSession,
        notification: &ServerNotification,
    ) -> bool {
        let ServerNotification::ThreadStatusChanged(status) = notification else {
            return false;
        };
        if status.status != ThreadStatus::Idle
            || !matches!(
                self.app_server_target,
                crate::AppServerTarget::LocalDaemon { .. }
            )
            || self.selected_backend_id() != server.backend_id()
        {
            return false;
        }
        let Ok(id) = ThreadId::from_string(&status.thread_id) else {
            return false;
        };
        let Some(channel) = self.threads.thread_event_channels.get(&id) else {
            return false;
        };
        let active = {
            let store = channel.store.lock().await;
            let Some(turn) = crate::chatwidget::ChatWidget::daemon_continuation(&store.turns)
            else {
                return false;
            };
            if store.active_turn_id() != Some(turn) {
                return false;
            }
            turn.to_owned()
        };
        let handle = server.request_handle();
        let read = handle.request_typed::<ThreadReadResponse>(ClientRequest::ThreadRead {
            request_id: RequestId::String(format!("recovery-idle-{active}")),
            params: ThreadReadParams {
                thread_id: status.thread_id.clone(),
                include_turns: false,
            },
        });
        match tokio::time::timeout(Duration::from_secs(5), read).await {
            Ok(Ok(response)) => matches!(response.thread.status, ThreadStatus::Active { .. }),
            _ => {
                tracing::warn!(%id, %active, "Could not verify idle status for a recovered turn");
                true
            }
        }
    }
}
