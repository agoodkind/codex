use super::*;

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

#[test]
fn ag_chat_tools_require_the_local_daemon_namespace_and_read_thread() {
    let provides = |server: &str, environment: Option<&str>| {
        provides_chat_tools(server, "codex_threads", environment, |name| {
            name == "read_thread"
        })
    };
    assert!(provides("codex_threads", None));
    assert!(!provides("codex_threads", Some("remote")));
    assert!(!provides("other", None));
    assert!(!provides_chat_tools(
        "codex_threads",
        "codex_threads",
        None,
        |_| false
    ));
}

#[test]
fn ag_only_one_launcher_restores_callers() {
    let owner = std::sync::OnceLock::new();
    assert!(!claim_launcher(false, || owner.set(1).is_ok()));
    assert!(claim_launcher(true, || owner.set(2).is_ok()));
    assert!(!claim_launcher(true, || owner.set(3).is_ok()));
    assert_eq!(owner.get(), Some(&2));
}
