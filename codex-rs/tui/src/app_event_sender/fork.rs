//! [ag] Records which server runs each chat and which servers are updating.

use super::AppEventSender;
use crate::backend_id::BackendId;
use crate::backend_id::ThreadKey;
use codex_app_server_protocol::ThreadServerChangedNotification;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

// [ag] A retained header shares the conversation's status without retaining its event channel.
#[derive(Debug)]
pub(crate) struct HeaderUpdateStatus {
    thread: ThreadKey,
    status: RequestStatus,
}

impl HeaderUpdateStatus {
    pub(crate) fn in_progress(&self) -> bool {
        self.status.updating(self.thread.backend_id)
            || self
                .status
                .threads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&self.thread)
                .is_some_and(|server| server.updating || server.retiring)
    }
}

// [ag] A request view can outlive the active pane. Do not retain its event channel.
#[derive(Clone, Debug, Default)]
pub(crate) struct RequestStatus {
    servers: Arc<Mutex<HashSet<BackendId>>>,
    coordinated_update: Arc<Mutex<Option<BackendId>>>,
    threads: Arc<Mutex<HashMap<ThreadKey, ThreadServerChangedNotification>>>,
    refusals: Arc<Mutex<HashMap<ThreadKey, String>>>,
    pub(crate) connection: Option<String>,
}

impl RequestStatus {
    pub(crate) fn set_refusal(&self, key: ThreadKey, details: String) {
        self.refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, details);
    }

    pub(crate) fn refusal(&self, key: ThreadKey) -> Option<String> {
        self.refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
    }

    fn clear_refusals(&self, owner: BackendId) {
        self.refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| key.backend_id != owner);
    }

    pub(crate) fn assignment(&self, key: ThreadKey) -> Option<ThreadServerChangedNotification> {
        self.threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
    }

    pub(crate) fn updating(&self, owner: BackendId) -> bool {
        self.coordinated_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some_and(|backend| backend == owner)
            || self
                .servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(&owner)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod releases; // [ag] Compare installed and assigned releases.

impl AppEventSender {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub(crate) fn set_coordinated_update(&self, owner: Option<BackendId>) -> bool {
        let mut current = self
            .request_status
            .coordinated_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *current == owner {
            return false;
        }
        *current = owner;
        true
    }

    pub(crate) fn header_update_status(&self, thread: ThreadKey) -> HeaderUpdateStatus {
        HeaderUpdateStatus {
            thread,
            status: self.request_status.clone(),
        }
    }

    pub(crate) fn set_daemon_updating(&self, owner: BackendId, updating: bool) -> bool {
        let mut servers = self
            .request_status
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if updating {
            servers.insert(owner)
        } else {
            self.request_status.clear_refusals(owner);
            servers.remove(&owner)
        }
    }

    pub(crate) fn set_thread_server(
        &self,
        key: ThreadKey,
        server: ThreadServerChangedNotification,
    ) {
        if !server.updating {
            self.request_status
                .refusals
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
        }
        self.request_status
            .threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, server);
    }

    pub(crate) fn clear_thread_servers(&self, owner: BackendId) {
        self.request_status.clear_refusals(owner);
        self.request_status
            .threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| key.backend_id != owner);
    }

    pub(crate) fn thread_server(&self, key: ThreadKey) -> Option<ThreadServerChangedNotification> {
        self.request_status.assignment(key)
    }

    // [ag] A replacement can serve one chat before the daemon changes its selected package.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    pub(crate) fn newest_server_release(
        &self,
        owner: BackendId,
        home: &std::path::Path,
    ) -> Option<String> {
        let installed = codex_app_server_daemon::fork_release::installed_daemon_versions(home).ok();
        let packages = installed
            .iter()
            .flat_map(|(current, next)| std::iter::once(current).chain(next));
        let assignments = self
            .request_status
            .threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        releases::newest(
            owner,
            assignments
                .iter()
                .map(|(key, server)| (key.backend_id, server.version.as_str())),
            packages.map(String::as_str),
        )
        .map(str::to_owned)
    }

    pub(crate) fn any_daemon_updating(&self) -> bool {
        self.request_status
            .coordinated_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
            || !self
                .request_status
                .servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }

    pub(crate) fn daemon_updating(&self, owner: BackendId) -> bool {
        self.request_status.updating(owner)
    }
}
