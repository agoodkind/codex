//! [ag] Transfers values from `store()` to the replacement server during an update.
//!
//! Releases include OpenAI's Code Mode host, which cannot list or export stored values.
//! Each cell that mentions `store` also saves the names of its keys in private entries.
//! The host commits both together. Export and import run short cells that exchange the
//! values through a private tool, which avoids the limits on visible output.
//!
//! Concurrent cells cannot see each other's writes, so each one needs its own private
//! entries. A numbered slot identifies them. The next cell reuses a slot after its cell
//! closes, which limits the slots to the largest number of concurrent cells.

use super::ReconnectInner;
use super::SessionBinding;
use crate::grpc_session::SHUTDOWN_ERROR;
use codex_code_mode_protocol::CellId;
use codex_code_mode_protocol::CodeModeNestedToolCall;
use codex_code_mode_protocol::CodeModeSessionDelegate;
use codex_code_mode_protocol::ExecuteRequest;
use codex_code_mode_protocol::NotificationFuture;
use codex_code_mode_protocol::ToolInvocationFuture;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use tokio_util::sync::CancellationToken;

mod transfer; // [ag]

const TRACK_KEYS: &str = include_str!("track_keys.js");
/// Records which private entries can name stored values in one host session.
#[derive(Default)]
pub(super) struct StoredKeys(Mutex<Slots>);

#[derive(Default)]
struct Slots {
    used: bool,
    running: Vec<bool>,
}

impl StoredKeys {
    /// Keep the added code on the first line to preserve line numbers in errors.
    pub(super) fn track(
        self: &Arc<Self>,
        mut request: ExecuteRequest,
        delegate: Arc<dyn CodeModeSessionDelegate>,
    ) -> (ExecuteRequest, Arc<dyn CodeModeSessionDelegate>) {
        let mut slots = self.lock();
        slots.used = true;
        if !request.source.contains("store") {
            return (request, delegate);
        }
        let slot = match slots.running.iter().position(|running| !running) {
            Some(slot) => slot,
            None => {
                slots.running.push(false);
                slots.running.len() - 1
            }
        };
        slots.running[slot] = true;
        let tracking = TRACK_KEYS.trim_end().replace("SLOT", &slot.to_string());
        request.source.insert_str(0, &tracking);
        let delegate = Arc::new(TrackedCell {
            delegate,
            keys: Arc::clone(self),
            slot,
        });
        (request, delegate)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slots> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Releases the slot when the cell closes, after the host has committed its values.
/// A lost close event leaves the slot reserved, because the cell may still run.
struct TrackedCell {
    delegate: Arc<dyn CodeModeSessionDelegate>,
    keys: Arc<StoredKeys>,
    slot: usize,
}

impl CodeModeSessionDelegate for TrackedCell {
    fn invoke_tool<'a>(
        &'a self,
        invocation: CodeModeNestedToolCall,
        cancellation_token: CancellationToken,
    ) -> ToolInvocationFuture<'a> {
        self.delegate.invoke_tool(invocation, cancellation_token)
    }

    fn notify<'a>(
        &'a self,
        call_id: String,
        cell_id: CellId,
        text: String,
        cancellation_token: CancellationToken,
    ) -> NotificationFuture<'a> {
        self.delegate
            .notify(call_id, cell_id, text, cancellation_token)
    }

    fn cell_closed(&self, cell_id: &CellId) {
        self.keys.lock().running[self.slot] = false;
        self.delegate.cell_closed(cell_id);
    }
}

impl ReconnectInner {
    /// Never open an empty host session to answer an export request.
    pub(super) async fn export_store(&self) -> Result<Vec<u8>, String> {
        let binding = self.live_binding().ok_or(SHUTDOWN_ERROR)?;
        let slots = binding.stored_keys.lock().running.len();
        transfer::export(&binding, slots).await
    }

    pub(super) async fn import_store(&self, checkpoint: Vec<u8>) -> Result<(), String> {
        let (next, batches) = transfer::decode(&checkpoint)?;
        let binding = self.start_generation(next)?;
        transfer::import(&binding, batches).await
    }

    /// Reject cell IDs from the previous server instead of matching them to new cells.
    fn start_generation(&self, next: u64) -> Result<SessionBinding, String> {
        let mut current = self.binding.lock().unwrap_or_else(PoisonError::into_inner);
        let binding = current
            .as_mut()
            .filter(|binding| !binding.session.inner.stopped.is_cancelled())
            .ok_or(SHUTDOWN_ERROR)?;
        if std::mem::replace(&mut binding.stored_keys.lock().used, true) {
            return Err("Restore Code Mode values into an unused session".into());
        }
        let generations = &self.provider.next_generation;
        generations.fetch_max(next, Ordering::Relaxed);
        binding.generation = generations.fetch_add(1, Ordering::Relaxed);
        Ok(binding.clone())
    }
}
