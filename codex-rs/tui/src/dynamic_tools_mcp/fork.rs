//! [ag] Restore the original task tool credentials over the private CLI restart socket.

use super::Callers;
use super::HashMap;
use super::ThreadId;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ListMcpServerStatusParams;
use codex_app_server_protocol::ListMcpServerStatusResponse;
use codex_app_server_protocol::McpServerStatusDetail;
use codex_app_server_protocol::RequestId;
use std::time::Duration;
use uuid::Uuid;

const DAEMON_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

// [ag] Detect whether the connected daemon provides the built-in `codex_threads` MCP server.
pub(crate) async fn probe_daemon_chat_tools(handle: &AppServerRequestHandle) -> bool {
    if matches!(handle, AppServerRequestHandle::Cloud(_)) {
        return false;
    }
    let request =
        handle.request_typed::<ListMcpServerStatusResponse>(ClientRequest::McpServerStatusList {
            request_id: RequestId::String(format!("daemon-chat-tools-{}", Uuid::new_v4())),
            params: ListMcpServerStatusParams {
                thread_id: None,
                server_name: Some(crate::dynamic_tools::DAEMON_NAMESPACE.to_string()),
                detail: Some(McpServerStatusDetail::ToolsAndAuthOnly),
                connector_id: None,
                environment_id: None,
                cursor: None,
                limit: None,
            },
        });
    let Ok(Ok(response)) = tokio::time::timeout(DAEMON_PROBE_TIMEOUT, request).await else {
        return false;
    };
    response.data.iter().any(|server| {
        server.name == crate::dynamic_tools::DAEMON_NAMESPACE
            && server.environment_id.is_none()
            && server.tools.contains_key("read_thread")
    })
}

// [ag] Omit the nine local chat tools from `codex_tui` when the daemon provides `codex_threads`,
// while keeping `read_thread` when Cloud task routing is active.
pub(super) fn should_include_chat_tool(
    tool_name: &str,
    daemon_chat_tools: bool,
    cloud_task_routing: bool,
) -> bool {
    if !daemon_chat_tools {
        return true;
    }
    tool_name == "read_thread" && cloud_task_routing
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
static LAUNCHER: std::sync::OnceLock<Callers> = std::sync::OnceLock::new();

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
static RESTORED: std::sync::Mutex<Option<HashMap<String, ThreadId>>> = std::sync::Mutex::new(None);

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn restore_callers(saved: HashMap<String, ThreadId>) -> anyhow::Result<()> {
    anyhow::ensure!(LAUNCHER.get().is_none(), "CLI task tools already started");
    *RESTORED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(saved);
    Ok(())
}

pub(super) fn callers() -> Callers {
    let callers = Callers::default();
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    if crate::cli_restart::enabled() && LAUNCHER.set(callers.clone()).is_ok() {
        let saved = RESTORED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        restore(
            &callers,
            saved.unwrap_or_default(),
            crate::cli_restart::task_tool_token(),
        );
    }
    callers
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn restore(callers: &Callers, saved: HashMap<String, ThreadId>, legacy: Option<uuid::Uuid>) {
    let mut registered = callers
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    registered.extend(saved.into_iter().map(|(token, id)| (token, Some(id))));
    if let Some(legacy) = legacy {
        registered.insert(format!("Bearer {legacy}"), None);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn saved_callers() -> HashMap<String, ThreadId> {
    LAUNCHER.get().map(snapshot).unwrap_or_default()
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn snapshot(callers: &Callers) -> HashMap<String, ThreadId> {
    callers
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter_map(|(token, owner)| owner.map(|id| (token.clone(), id)))
        .collect()
}

pub(super) fn bind_or_resume(
    callers: &mut HashMap<String, Option<ThreadId>>,
    thread: Option<ThreadId>,
    token: String,
) -> String {
    // An older launcher shared one credential. It cannot identify a Cloud caller.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    if thread.is_some()
        && !callers.contains_key(&token)
        && let Some(legacy) = crate::cli_restart::task_tool_token().map(|id| format!("Bearer {id}"))
        && callers.get(&legacy) == Some(&None)
    {
        return legacy;
    }
    callers.insert(token.clone(), thread);
    token
}

#[cfg(all(
    test,
    any(target_os = "macos", target_os = "linux", target_os = "windows")
))]
mod tests;
