use super::*;
use pretty_assertions::assert_eq;

// [ag] The same skill URI can identify different instructions on different servers.
#[test]
fn ag_mcp_command_requests_keep_thread_and_skill_identity() -> Result<()> {
    let list = json!({
        "id": 1,
        "method": "mcpServer/command/list",
        "params": { "threadId": "thread-1" }
    });
    let resolve = json!({
        "id": 2,
        "method": "mcpServer/command/resolve",
        "params": {
            "threadId": "thread-1",
            "server": "docs",
            "name": "pdf",
            "skillUri": "skill://pdf/SKILL.md",
            "arguments": {}
        }
    });
    for wire in [list, resolve] {
        let request: ClientRequest = serde_json::from_value(wire.clone())?;
        assert_eq!(
            request.serialization_scope(),
            Some(ClientRequestSerializationScope::Thread {
                thread_id: "thread-1".to_string()
            })
        );
        assert_eq!(serde_json::to_value(request)?, wire);
    }
    Ok(())
}
