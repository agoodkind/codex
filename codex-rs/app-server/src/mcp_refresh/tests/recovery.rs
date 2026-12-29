use super::*;
use codex_config::TuiTools;
use codex_core::active_turn_record::TerminalOwner;

#[tokio::test]
async fn ag_history_recovery_restores_only_the_original_terminal_tools() -> anyhow::Result<()> {
    let (home, manager, loader, _) = refresh_test_state().await?;
    let original = TuiTools::new(1, format!("Bearer {}", uuid::Uuid::new_v4()));
    let other = TuiTools::new(1, format!("Bearer {}", uuid::Uuid::new_v4()));
    let initial = loader
        .load_for_cwd(
            Some(original.overrides()),
            ConfigOverrides::default(),
            Some(home.path().join("good")),
        )
        .await?;
    let credential =
        TuiTools::from_session(&initial.config_layer_stack).expect("original terminal");
    let config = loader
        .load_for_cwd(
            None,
            ConfigOverrides::default(),
            Some(home.path().join("good")),
        )
        .await?;
    let thread = manager
        .start_thread(codex_core::StartThreadOptions::new(config))
        .await?
        .thread;

    thread.reconnect_tui_tools(&original).await?;
    let legacy = thread.config().await;
    assert!(!legacy.mcp_servers.get().contains_key("codex_tui"));
    thread
        .thread_extension_data()
        .insert(TerminalOwner(credential.fingerprint()));
    thread.reconnect_tui_tools(&other).await?;
    let rejected = thread.config().await;
    assert!(!rejected.mcp_servers.get().contains_key("codex_tui"));

    thread.reconnect_tui_tools(&original).await?;
    let current = thread.config().await;
    let reloaded = load_refresh_config(&current, &loader).await?;
    let expected: McpServerConfig = serde_json::from_value(original.config())?;
    for config in [current.as_ref(), &reloaded] {
        assert!(config.mcp_servers.get().get("codex_tui") == Some(&expected));
    }
    Ok(())
}
