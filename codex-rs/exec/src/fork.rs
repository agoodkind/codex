use super::AppServerClient;
use super::ClientRequest;
use super::RequestId;
use codex_app_server_protocol::ThreadInjectItemsParams;
use codex_app_server_protocol::ThreadInjectItemsResponse;
use codex_context_fragments::chat_fork_instruction;

pub(super) async fn instruct(
    client: &AppServerClient,
    request_id: RequestId,
    parent: &str,
    child: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(parent != child, "The server returned the original chat.");
    let _: ThreadInjectItemsResponse = super::send_request_with_response(
        client,
        ClientRequest::ThreadInjectItems {
            request_id,
            params: ThreadInjectItemsParams {
                thread_id: child.to_string(),
                items: vec![serde_json::to_value(chat_fork_instruction())?],
            },
        },
        "thread/inject_items",
    )
    .await
    .map_err(|err| anyhow::anyhow!("Could not save the instruction for fork {child}: {err}"))?;
    Ok(())
}
