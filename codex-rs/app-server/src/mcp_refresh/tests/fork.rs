use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_only_the_original_terminal_can_reconnect_its_task_tools() -> anyhow::Result<()> {
    use codex_config::TuiTools;
    use codex_config::types::McpServerTransportConfig;

    let (home, manager, loader, _) = refresh_test_state().await?;
    let original = TuiTools::new(1, format!("Bearer {}", uuid::Uuid::new_v4()));
    let config = loader
        .load_for_cwd(
            Some(original.overrides()),
            ConfigOverrides::default(),
            Some(home.path().join("good")),
        )
        .await?;
    let thread = manager
        .start_thread(codex_core::StartThreadOptions::new(config))
        .await?
        .thread;
    let other = TuiTools::new(2, format!("Bearer {}", uuid::Uuid::new_v4()));
    let mut restarted = original.config();
    restarted["url"] = json!("http://127.0.0.1:3/mcp");
    let restarted = TuiTools::from_config(&restarted).expect("replacement terminal");
    for (candidate, expected) in [(&other, &original), (&restarted, &restarted)] {
        thread.reconnect_tui_tools(candidate).await?;
        let current = thread.config().await;
        let reloaded = load_refresh_config(&current, &loader).await?;
        for config in [current.as_ref(), &reloaded] {
            let server = &config.mcp_servers.get()["codex_tui"];
            let McpServerTransportConfig::StreamableHttp { url, .. } = &server.transport else {
                panic!("expected a local HTTP connection");
            };
            assert_eq!(url, &expected.url());
        }
    }
    Ok(())
}
