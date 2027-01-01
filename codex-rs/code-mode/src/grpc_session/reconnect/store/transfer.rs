use super::*;
use codex_code_mode_protocol::CodeModeSession;
use codex_code_mode_protocol::CodeModeToolKind;
use codex_code_mode_protocol::CodeModeToolResult;
use codex_code_mode_protocol::RuntimeResponse;
use codex_code_mode_protocol::ToolDefinition;
use codex_protocol::ToolName;
use serde_json::Value;
use serde_json::json;
use std::collections::VecDeque;
use std::time::Duration;

const EXPORT_STORE: &str = include_str!("../export_store.js");
const IMPORT_STORE: &str = include_str!("../import_store.js");
const TRANSFER_TOOL: &str = "codex_store_transfer";
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);
const CHECKPOINT_VERSION: u64 = 2;

/// Pairs of a key and its JSON value, grouped to stay below the host's message limit.
pub(super) type Batch = Vec<(String, String)>;

pub(super) async fn export(binding: &SessionBinding, slots: usize) -> Result<Vec<u8>, String> {
    let transfer = Arc::new(Transfer::default());
    if slots > 0 {
        let source = EXPORT_STORE.replace("SLOTS", &slots.to_string());
        run_cell(binding, transfer_request(source), transfer.clone()).await?;
    }
    let batches = std::mem::take(&mut *transfer.lock());
    serde_json::to_vec(&(CHECKPOINT_VERSION, binding.generation, batches))
        .map_err(|error| error.to_string())
}

pub(super) fn decode(checkpoint: &[u8]) -> Result<(u64, VecDeque<Batch>), String> {
    let (version, generation, batches): (u64, u64, VecDeque<Batch>) =
        serde_json::from_slice(checkpoint).map_err(|_| "Invalid Code Mode checkpoint")?;
    if version != CHECKPOINT_VERSION {
        return Err("Unsupported Code Mode checkpoint".into());
    }
    let next = generation
        .checked_add(1)
        .ok_or("Invalid Code Mode checkpoint")?;
    Ok((next, batches))
}

pub(super) async fn import(
    binding: &SessionBinding,
    batches: VecDeque<Batch>,
) -> Result<(), String> {
    if batches.is_empty() {
        return Ok(());
    }
    let (request, delegate) = binding.stored_keys.track(
        transfer_request(IMPORT_STORE.into()),
        Arc::new(Transfer(Mutex::new(batches))),
    );
    run_cell(binding, request, delegate).await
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

#[cfg(test)]
mod tests;
