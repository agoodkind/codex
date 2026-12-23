//! [ag] Fork additions to `task_mentions`.

use super::*;
use codex_app_server_protocol::ListMcpServerStatusParams;
use codex_app_server_protocol::ListMcpServerStatusResponse;
use codex_app_server_protocol::McpServerConnectionStatus;
use codex_app_server_protocol::McpServerStatusDetail;

// [ag] A loaded thread can ignore resume overrides. Check its own connection
// before offering references that require the model to call read_thread.
pub(crate) async fn can_read_tasks(handle: &AppServerRequestHandle, thread_id: ThreadId) -> bool {
    let request =
        handle.request_typed::<ListMcpServerStatusResponse>(ClientRequest::McpServerStatusList {
            request_id: RequestId::String(format!("task-tools-{}", Uuid::new_v4())),
            params: ListMcpServerStatusParams {
                thread_id: Some(thread_id.to_string()),
                server_name: Some(crate::dynamic_tools::NAMESPACE.to_string()),
                detail: Some(McpServerStatusDetail::ToolsAndAuthOnly),
                connector_id: None,
                environment_id: None,
                cursor: None,
                limit: None,
            },
        });
    let Ok(Ok(response)) = tokio::time::timeout(SEARCH_TIMEOUT, request).await else {
        tracing::warn!(%thread_id, "Could not verify task tools for this conversation");
        return false;
    };
    response.data.iter().any(|server| {
        server.name == crate::dynamic_tools::NAMESPACE
            && server.environment_id.is_none()
            && server.runtime_status == Some(McpServerConnectionStatus::Connected)
            && server.tools.contains_key("read_thread")
    })
}
