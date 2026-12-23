//! [ag] Transfers values from `store()` to the replacement server during an update.
//!
//! Releases include OpenAI's Code Mode host, which cannot list or export stored values.
//! Each cell that mentions `store` also saves the names of its keys under a private key.
//! The host commits both together. Export and import run short cells that exchange the
//! values through a private tool, which avoids the limits on visible output.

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

type Entries = Vec<(String, String)>;

/// Identifies the cells that can have stored values in the current host session.
#[derive(Default)]
pub(super) struct StoredKeys {
    state: Mutex<TrackedCells>,
}

#[derive(Default)]
struct TrackedCells {
    // A replaced host loses its stored values, so its cells no longer apply.
    generation: u64,
    used: bool,
    tokens: Vec<String>,
}

impl StoredKeys {
    /// Keep the added code on the first line to preserve line numbers in errors.
    pub(super) fn track(&self, generation: u64, mut request: ExecuteRequest) -> ExecuteRequest {
        self.with(generation, |cells| {
            cells.used = true;
            if request.source.contains("store") {
                let token = uuid::Uuid::new_v4().simple().to_string();
                let tracking = TRACK_KEYS.trim_end().replace("TOKEN", &token);
                request.source.insert_str(0, &tracking);
                cells.tokens.push(token);
            }
        });
        request
    }

    fn with<T>(&self, generation: u64, read: impl FnOnce(&mut TrackedCells) -> T) -> T {
        let mut cells = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if cells.generation != generation {
            *cells = TrackedCells {
                generation,
                ..Default::default()
            };
        }
        read(&mut cells)
    }
}

impl ReconnectInner {
    /// Never open an empty host session to answer an export request.
    pub(super) async fn export_store(&self) -> Result<Vec<u8>, String> {
        let binding = self.live_binding().ok_or(SHUTDOWN_ERROR)?;
        let tokens = self
            .stored_keys
            .with(binding.generation, |cells| cells.tokens.clone());
        let mut entries = Entries::new();
        if !tokens.is_empty() {
            let tokens = serde_json::to_string(&tokens).map_err(|error| error.to_string())?;
            let transfer = Arc::new(Transfer::default());
            let source = EXPORT_STORE.replace("TOKENS", &tokens);
            run_cell(&binding, transfer_request(source), Arc::clone(&transfer)).await?;
            entries = std::mem::take(&mut *transfer.lock());
        }
        serde_json::to_vec(&json!({
            "version": CHECKPOINT_VERSION,
            "generation": binding.generation,
            "entries": entries,
        }))
        .map_err(|error| error.to_string())
    }

    pub(super) async fn import_store(&self, checkpoint: &[u8]) -> Result<(), String> {
        let invalid = || "Invalid Code Mode checkpoint".to_string();
        let mut checkpoint: Value = serde_json::from_slice(checkpoint).map_err(|_| invalid())?;
        if checkpoint["version"] != CHECKPOINT_VERSION {
            return Err("Unsupported Code Mode checkpoint".into());
        }
        let next = checkpoint["generation"]
            .as_u64()
            .and_then(|generation| generation.checked_add(1))
            .ok_or_else(invalid)?;
        let entries: Entries =
            serde_json::from_value(checkpoint["entries"].take()).map_err(|_| invalid())?;
        let binding = self.start_generation(next)?;
        if entries.is_empty() {
            return Ok(());
        }
        let request = self
            .stored_keys
            .track(binding.generation, transfer_request(IMPORT_STORE.into()));
        run_cell(&binding, request, Arc::new(Transfer(Mutex::new(entries)))).await
    }

    /// Reject cell IDs from the previous server instead of matching them to new cells.
    fn start_generation(&self, next: u64) -> Result<SessionBinding, String> {
        let mut current = self.binding.lock().unwrap_or_else(PoisonError::into_inner);
        let binding = current
            .as_mut()
            .filter(|binding| !binding.session.inner.stopped.is_cancelled())
            .ok_or(SHUTDOWN_ERROR)?;
        if self
            .stored_keys
            .with(binding.generation, |cells| cells.used)
        {
            return Err("Restore Code Mode values into an unused session".into());
        }
        let generations = &self.provider.next_generation;
        generations.fetch_max(next, Ordering::Relaxed);
        binding.generation = generations.fetch_add(1, Ordering::Relaxed);
        self.stored_keys
            .with(binding.generation, |cells| cells.used = true);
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
        source,
        yield_time_ms: Some(TRANSFER_TIMEOUT.as_millis() as u64),
        max_output_tokens: None,
    }
}

async fn run_cell(
    binding: &SessionBinding,
    request: ExecuteRequest,
    transfer: Arc<Transfer>,
) -> Result<(), String> {
    let run = async {
        let cell = binding
            .session
            .execute(request, transfer, /*preempt*/ None)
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

/// Collects exported values, or supplies the values to import.
#[derive(Default)]
struct Transfer(Mutex<Entries>);

impl Transfer {
    fn lock(&self) -> std::sync::MutexGuard<'_, Entries> {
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
            let input = invocation.input.unwrap_or_default();
            let mut entries = self.lock();
            if let (Some(key), Some(value)) = (input["key"].as_str(), input["value"].as_str()) {
                entries.push((key.into(), value.into()));
                return Ok(CodeModeToolResult::Json(Value::Null));
            }
            let values = std::mem::take(&mut *entries);
            Ok(CodeModeToolResult::Json(json!(values)))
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
