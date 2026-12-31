use super::*;
use crate::dynamic_tools_mcp::McpConfig;
use serde_json::json;

#[test]
fn ag_cli_restart_preserves_only_confirmed_task_callers() {
    let original = McpConfig {
        server: json!({}),
        callers: Callers::default(),
    };
    let first = ThreadId::new();
    let second = ThreadId::new();
    let mut first_config = None;
    let mut second_config = None;
    original
        .install(&mut first_config, None)
        .unwrap()
        .bind(first);
    original
        .install(&mut second_config, None)
        .unwrap()
        .bind(second);
    let _pending = original.install(&mut None, None).unwrap();
    let saved = snapshot(&original.callers);
    assert_eq!(saved.len(), 2);
    let restarted = McpConfig {
        server: json!({}),
        callers: Callers::default(),
    };
    restore(&restarted.callers, saved, None);
    let mut resumed = None;
    assert!(restarted.install(&mut resumed, Some(first)).is_none());
    assert!(first_config == resumed);
    assert!(second_config != resumed);
}

#[test]
fn ag_codex_tui_omits_chat_tools_when_daemon_provides_codex_threads_and_keeps_cloud_read_thread() {
    let chat_tools = [
        "list_threads",
        "list_archived_threads",
        "read_thread",
        "wait_threads",
        "send_message_to_thread",
        "create_thread",
        "fork_thread",
        "set_thread_title",
        "set_thread_archived",
    ];
    for tool in chat_tools {
        assert!(should_include_chat_tool(tool, false, false));
        assert!(!should_include_chat_tool(tool, true, false));
    }
    assert!(should_include_chat_tool("read_thread", true, true));
    assert!(!should_include_chat_tool(
        "send_message_to_thread",
        true,
        true
    ));
    assert!(!should_include_chat_tool("list_threads", true, true));
}
