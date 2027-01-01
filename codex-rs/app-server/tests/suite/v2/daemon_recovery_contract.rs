use super::connect_default_daemon_client;
use super::create_config_toml;
use super::request_shutdown;
use super::spawn_server;
use super::wait_success;
use anyhow::Context;
use anyhow::Result;
use codex_app_server_transport::daemon_recovery_file_path;
use pretty_assertions::assert_eq;
use tempfile::TempDir;

#[tokio::test]
async fn ag_managed_server_preserves_unreadable_recovery_during_start_and_shutdown() -> Result<()> {
    let home = TempDir::new()?;
    create_config_toml(home.path(), "http://127.0.0.1:1", "never")?;
    let socket_path = home.path().join("control/server.sock");
    let recovery_file = daemon_recovery_file_path(home.path());
    std::fs::create_dir_all(recovery_file.parent().context("snapshot parent")?)?;
    let invalid = br#"["codex-interrupted-v2:{}"]"#;
    std::fs::write(&recovery_file, invalid)?;
    let mut server = spawn_server(home.path(), &socket_path)?;
    let _client = connect_default_daemon_client(&socket_path).await?;
    assert_eq!(std::fs::read(&recovery_file)?, invalid);
    request_shutdown(&server, &socket_path).await?;
    wait_success(&mut server).await?;
    assert_eq!(std::fs::read(&recovery_file)?, invalid);
    Ok(())
}
