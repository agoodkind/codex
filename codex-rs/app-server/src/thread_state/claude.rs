use super::ThreadStateManager;
use super::ThreadStateManagerInner;
use crate::daemon_threads::claude::Inbox;
use crate::daemon_threads::claude::SendRequest;
use codex_protocol::ThreadId;
use tokio::sync::mpsc;

impl ThreadStateManager {
    pub(super) fn sync_claude(&self, state: &mut ThreadStateManagerInner, id: ThreadId) {
        let Some(entry) = state.threads.get_mut(&id) else {
            return;
        };
        let local = entry
            .subscriptions
            .iter()
            .filter_map(|(conn, sub)| {
                (sub.owners.contains(&id) && !state.remote_control_connections.contains(conn))
                    .then_some(*conn)
            })
            .collect::<Vec<_>>();
        if local.is_empty() {
            entry.claude = None;
        } else if let Some(inbox) = &entry.claude
            && !inbox.clients.is_closed()
        {
            inbox.clients.send_replace(local);
        } else if let Some(handles) = self.daemon_threads.handles() {
            entry.claude = Some(Inbox::start(id, local, handles));
        }
    }

    pub(crate) async fn claude_sender(&self, id: ThreadId) -> Option<mpsc::Sender<SendRequest>> {
        let state = self.state.lock().await;
        let inbox = state.threads.get(&id)?.claude.as_ref()?;
        (!inbox.clients.is_closed()).then(|| inbox.requests.clone())
    }

    pub(crate) async fn rename_claude(&self, id: ThreadId, name: String) {
        let state = self.state.lock().await;
        if let Some(inbox) = state.threads.get(&id).and_then(|t| t.claude.as_ref()) {
            inbox.title.send_replace(Some(name));
        }
    }
}
