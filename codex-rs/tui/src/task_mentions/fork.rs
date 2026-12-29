//! [ag] Fork additions to `task_mentions`.

use super::*;
use codex_app_server_protocol::ListMcpServerStatusParams;
use codex_app_server_protocol::ListMcpServerStatusResponse;
use codex_app_server_protocol::McpServerConnectionStatus;
use codex_app_server_protocol::McpServerStatusDetail;

// A single check covers both lists. Dropping the open search cancels this wait.
pub(super) async fn wait_for_task_tools(
    transport: ThreadToolTransport,
    caller: AppServerRequestHandle,
    thread_id: ThreadId,
    query: String,
    events: AppEventSender,
) {
    if !matches!(transport, ThreadToolTransport::Mcp(_)) {
        return;
    }
    wait_until_readable(
        || can_read_tasks(&caller, thread_id),
        || {
            events.send(AppEvent::TaskSearchResult {
                thread_id,
                cloud_epoch: None,
                query,
                matches: Vec::new(),
                unavailable: true,
            });
        },
    )
    .await;
}

async fn wait_until_readable<F: Future<Output = bool>>(
    mut ready: impl FnMut() -> F,
    unavailable: impl FnOnce(),
) {
    if ready().await {
        return;
    }
    unavailable();
    let mut delay = Duration::from_millis(250);
    loop {
        tokio::time::sleep(delay).await;
        if ready().await {
            return;
        }
        delay = (delay * 2).min(Duration::from_secs(4));
    }
}

#[cfg(test)]
mod tests;

// [ag] A loaded thread can ignore resume overrides. Check its own connection
// before offering references that require the model to call read_thread.
pub(crate) async fn can_read_tasks(handle: &AppServerRequestHandle, thread_id: ThreadId) -> bool {
    if server_has_read_thread(handle, thread_id, crate::dynamic_tools::DAEMON_NAMESPACE).await {
        return true;
    }
    server_has_read_thread(handle, thread_id, crate::dynamic_tools::NAMESPACE).await
}

async fn server_has_read_thread(
    handle: &AppServerRequestHandle,
    thread_id: ThreadId,
    server_name: &str,
) -> bool {
    let request =
        handle.request_typed::<ListMcpServerStatusResponse>(ClientRequest::McpServerStatusList {
            request_id: RequestId::String(format!("task-tools-{}", Uuid::new_v4())),
            params: ListMcpServerStatusParams {
                thread_id: Some(thread_id.to_string()),
                server_name: Some(server_name.to_string()),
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
        server.name == server_name
            && server.environment_id.is_none()
            && server.runtime_status == Some(McpServerConnectionStatus::Connected)
            && server.tools.contains_key("read_thread")
    })
}
