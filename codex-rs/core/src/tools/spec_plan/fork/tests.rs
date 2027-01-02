use super::prefer_direct_chat_read;
use codex_mcp::McpServerSource;
use codex_tools::ToolExposures;

#[test]
fn ag_direct_chat_reads_require_the_daemon_and_allow_direct_exposure() {
    let daemon = McpServerSource::Extension {
        id: "daemon_threads_mcp".into(),
        host_owned_apps: false,
    };
    let other = McpServerSource::Extension {
        id: "other".into(),
        host_owned_apps: false,
    };
    for tool in ["read_thread", "list_threads"] {
        let direct = |source, strict, omitted| {
            prefer_direct_chat_read(source, "codex_threads", tool, strict, omitted)
        };
        assert!(direct(&daemon, false, ToolExposures::empty()));
        assert!(!direct(
            &McpServerSource::Config,
            false,
            ToolExposures::empty()
        ));
        assert!(!direct(&other, false, ToolExposures::empty()));
        assert!(!direct(&daemon, true, ToolExposures::empty()));
        assert!(!direct(&daemon, false, ToolExposures::DIRECT));
        assert!(!prefer_direct_chat_read(
            &daemon,
            "codex_tui",
            tool,
            false,
            ToolExposures::empty()
        ));
    }
}
