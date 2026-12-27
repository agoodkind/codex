//! [ag] Order each client resume after the daemon restores that chat's history.
use std::collections::BTreeSet;
use tokio::sync::watch;

#[derive(Clone)]
pub(crate) struct PendingRecovery(watch::Sender<BTreeSet<String>>);

impl Default for PendingRecovery {
    fn default() -> Self {
        Self(watch::Sender::new(BTreeSet::new()))
    }
}

impl PendingRecovery {
    pub(crate) fn register(&self, ids: &BTreeSet<String>) {
        self.0.send_replace(ids.clone());
    }

    pub(super) async fn wait(&self, id: &str) {
        if self.contains(id) {
            let mut changes = self.0.subscribe();
            let _ = changes.wait_for(|ids| !ids.contains(id)).await;
        }
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.0.borrow().contains(id)
    }

    pub(crate) fn restoring(&self, id: &str) -> impl Drop + use<> {
        Completion(self.clone(), id.to_owned())
    }
}

struct Completion(PendingRecovery, String);

impl Drop for Completion {
    fn drop(&mut self) {
        let Self(pending, id) = self;
        pending.0.send_if_modified(|ids| ids.remove(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::poll;

    #[tokio::test]
    async fn ag_recovery_waits_for_only_the_requested_chat() {
        let pending = PendingRecovery::default();
        pending.register(&BTreeSet::from(["first".into(), "second".into()]));
        let first = pending.restoring("first");
        let second = pending.restoring("second");
        let mut client = std::pin::pin!(pending.wait("first"));
        assert!(poll!(&mut client).is_pending());
        assert!(poll!(Box::pin(pending.wait("other"))).is_ready());
        drop(second);
        assert!(poll!(&mut client).is_pending());
        drop(first);
        assert!(poll!(&mut client).is_ready());
    }
}
