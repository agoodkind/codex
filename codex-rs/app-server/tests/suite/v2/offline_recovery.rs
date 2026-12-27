//! [ag] A reconnect hint alone cannot authorize recovery.
use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_offline_recovery_ignores_a_hint_without_a_verified_update() -> Result<()> {
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    let (_blocked, pending) = oneshot::channel();
    let (mock, _completions) =
        start_streaming_sse_server(vec![vec![stream_chunk(Some(pending), "Original")?]]).await;
    create_config_toml(&root, mock.uri(), "never")?;
    let public = app_server_control_socket_path(&root)?;
    let public = public.as_path();
    let mut source = spawn_server(&root, public)?;
    let mut client = connect_default_daemon_client(public).await?;
    let id = start_thread(&mut client, 2, json!({})).await?.thread.id;
    let started = request(
        &mut client,
        3,
        "turn/start",
        json!({"threadId":id,"input":[{"type":"text","text":"Hello"}]}),
    )
    .await?;
    wait_for_requests(&mock, 1).await?;
    source.kill().await?;
    let mut next = spawn_server(&root, public)?;
    let mut attached = connect_default_daemon_client(public).await?;
    let history = request(
        &mut attached,
        2,
        "thread/resume",
        json!({"threadId": id, "config":{"__codex_recover_turn":started["turn"]["id"]}}),
    )
    .await?;
    let turns = history["thread"]["turns"].as_array().context("turns")?;
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["status"], "interrupted");
    assert_eq!(mock.requests().await.len(), 1);
    next.kill().await?;
    Ok(())
}
