use codex_app_server_protocol::ThreadItemOutputDeferral;
use codex_app_server_protocol::ThreadItemPayload;
use codex_protocol::mcp::plain_output_text;

pub(super) fn defer_item_output(
    item: &mut ThreadItemPayload,
    options: &ThreadItemOutputDeferral,
) -> bool {
    match item {
        ThreadItemPayload::CommandExecution {
            status: codex_app_server_protocol::CommandExecutionStatus::Completed,
            exit_code: Some(0),
            aggregated_output,
            ..
        } if options.command_execution
            && aggregated_output
                .as_ref()
                .is_some_and(|output| !output.is_empty()) =>
        {
            *aggregated_output = None;
        }
        ThreadItemPayload::McpToolCall {
            server,
            status: codex_app_server_protocol::McpToolCallStatus::Completed,
            result: Some(result),
            error: None,
            app_context,
            mcp_app_resource_uri: None,
            mcp_app_ui: None,
            ..
        } if options.mcp_tool_call
            && server != "codex_app"
            && app_context
                .as_ref()
                .is_none_or(|ctx| ctx.resource_uri.is_none())
            && is_deferrable_mcp_result(result) =>
        {
            result.content.clear();
        }
        _ => return false,
    }
    true
}

fn is_deferrable_mcp_result(result: &codex_app_server_protocol::McpToolCallResult) -> bool {
    if result.structured_content.is_some() || result.meta.is_some() {
        return false;
    }
    let mut has_text = false;
    for block in &result.content {
        let Some(text) = plain_output_text(block) else {
            return false;
        };
        has_text |= !text.is_empty();
    }
    has_text
}
