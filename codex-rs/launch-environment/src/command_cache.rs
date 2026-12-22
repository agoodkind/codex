//! [ag] An external command can read any export. Share its output only within one launch.
use std::fmt;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::Weak;
use tokio::sync::Mutex as AsyncMutex;

use crate::Variables;

type Slot<T> = Arc<AsyncMutex<Option<T>>>;

struct Entry<T> {
    environment: Weak<Variables>,
    slot: Slot<T>,
}

pub struct CommandCache<T> {
    process: Slot<T>,
    launches: Mutex<Vec<Entry<T>>>,
}

impl<T> Default for CommandCache<T> {
    fn default() -> Self {
        Self {
            process: Arc::default(),
            launches: Mutex::default(),
        }
    }
}

impl<T> fmt::Debug for CommandCache<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandCache").finish_non_exhaustive()
    }
}

impl<T> CommandCache<T> {
    pub fn current(&self) -> Slot<T> {
        let Some(snapshot) = crate::snapshot() else {
            return Arc::clone(&self.process);
        };
        let environment = snapshot.downgrade();
        let mut launches = self
            .launches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        launches.retain(|entry| entry.environment.strong_count() > 0);
        if let Some(entry) = launches
            .iter()
            .find(|entry| entry.environment.ptr_eq(&environment))
        {
            return Arc::clone(&entry.slot);
        }
        let slot = Arc::default();
        launches.push(Entry {
            environment,
            slot: Arc::clone(&slot),
        });
        slot
    }

    pub fn cached(&self) -> Option<T>
    where
        T: Clone,
    {
        self.current().try_lock().ok()?.clone()
    }

    pub async fn invalidate(&self) {
        *self.current().lock().await = None;
    }
}
