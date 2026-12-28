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
