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
use codex_code_mode_protocol::CodeModeSession;
use codex_code_mode_protocol::CodeModeSessionDelegate;
use codex_code_mode_protocol::CodeModeToolKind;
use codex_code_mode_protocol::CodeModeToolResult;
use codex_code_mode_protocol::ExecuteRequest;
use codex_code_mode_protocol::NotificationFuture;
use codex_code_mode_protocol::RuntimeResponse;
use codex_code_mode_protocol::ToolDefinition;
use codex_code_mode_protocol::ToolInvocationFuture;
use codex_protocol::ToolName;
use serde_json::Value;
use serde_json::json;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const TRACK_KEYS: &str = include_str!("track_keys.js");
const EXPORT_STORE: &str = include_str!("export_store.js");
const IMPORT_STORE: &str = include_str!("import_store.js");
const TRANSFER_TOOL: &str = "codex_store_transfer";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);
const CHECKPOINT_VERSION: u64 = 2;

/// Pairs of a key and its JSON value, grouped to stay below the host's message limit.
type Batch = Vec<(String, String)>;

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
        let transfer = Arc::new(Transfer::default());
        if slots > 0 {
            let source = EXPORT_STORE.replace("SLOTS", &slots.to_string());
            run_cell(&binding, transfer_request(source), transfer.clone()).await?;
        }
        let batches = std::mem::take(&mut *transfer.lock());
        serde_json::to_vec(&(CHECKPOINT_VERSION, binding.generation, batches))
            .map_err(|error| error.to_string())
    }

    pub(super) async fn import_store(&self, checkpoint: Vec<u8>) -> Result<(), String> {
        let (version, generation, batches): (u64, u64, VecDeque<Batch>) =
            serde_json::from_slice(&checkpoint).map_err(|_| "Invalid Code Mode checkpoint")?;
        if version != CHECKPOINT_VERSION {
            return Err("Unsupported Code Mode checkpoint".into());
        }
        let next = generation
            .checked_add(1)
            .ok_or("Invalid Code Mode checkpoint")?;
        let binding = self.start_generation(next)?;
        if batches.is_empty() {
            return Ok(());
        }
        let (request, delegate) = binding.stored_keys.track(
            transfer_request(IMPORT_STORE.into()),
            Arc::new(Transfer(Mutex::new(batches))),
        );
        run_cell(&binding, request, delegate).await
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

fn transfer_request(source: String) -> ExecuteRequest {
    ExecuteRequest {
        tool_call_id: TRANSFER_TOOL.into(),
        enabled_tools: vec![ToolDefinition {
            name: TRANSFER_TOOL.into(),
            tool_name: ToolName::plain(TRANSFER_TOOL),
            description: String::new(),
            kind: CodeModeToolKind::Function,
            signature: None,
            input_schema: None,
            input_schema_max_bytes: None,
            output_schema: None,
        }],
        namespace_instructions: Default::default(),
        source,
        yield_time_ms: Some(TRANSFER_TIMEOUT.as_millis() as u64),
        max_output_tokens: None,
    }
}

async fn run_cell(
    binding: &SessionBinding,
    request: ExecuteRequest,
    delegate: Arc<dyn CodeModeSessionDelegate>,
) -> Result<(), String> {
    let run = async {
        let cell = binding
            .session
            .execute(request, delegate, /*preempt*/ None)
            .await?;
        cell.initial_response().await
    };
    let response = tokio::time::timeout(TRANSFER_TIMEOUT, run)
        .await
        .map_err(|_| "Code Mode did not finish the transfer of stored values".to_string())??;
    match response {
        RuntimeResponse::Result {
            error_text: None, ..
        } => Ok(()),
        RuntimeResponse::Result {
            error_text: Some(error),
            ..
        } => Err(error),
        _ => Err("Code Mode stopped the transfer of stored values".into()),
    }
}

/// Collects exported batches, or supplies one batch for each import request.
#[derive(Default)]
struct Transfer(Mutex<VecDeque<Batch>>);

impl Transfer {
    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Batch>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CodeModeSessionDelegate for Transfer {
    fn invoke_tool<'a>(
        &'a self,
        invocation: CodeModeNestedToolCall,
        _cancellation_token: CancellationToken,
    ) -> ToolInvocationFuture<'a> {
        Box::pin(async move {
            let mut input = invocation.input.unwrap_or_default();
            let Some(entries) = input.get_mut("entries") else {
                return Ok(CodeModeToolResult::Json(json!(self.lock().pop_front())));
            };
            let batch =
                serde_json::from_value(entries.take()).map_err(|error| error.to_string())?;
            self.lock().push_back(batch);
            Ok(CodeModeToolResult::Json(Value::Null))
        })
    }

    fn notify<'a>(
        &'a self,
        _call_id: String,
        _cell_id: CellId,
        _text: String,
        _cancellation_token: CancellationToken,
    ) -> NotificationFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn cell_closed(&self, _cell_id: &CellId) {}
}
