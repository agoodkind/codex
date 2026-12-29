use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_offline_recovery_lists_chat_locks_without_reading_rollouts() -> Result<()> {
    let root = tempfile::tempdir()?;
    assert!(writer_ids(root.path())?.is_empty());
    let locks = root.path().join("thread-writer-locks");
    std::fs::create_dir(&locks)?;
    for name in ["second.lock", "first.lock", ".coordination.lock", "other"] {
        std::fs::write(locks.join(name), "")?;
    }
    assert_eq!(writer_ids(root.path())?, ["first", "second"]);
    Ok(())
}

#[tokio::test]
async fn ag_update_requires_confirmation_when_source_can_mirror_exports() -> Result<()> {
    use futures::SinkExt;
    use futures::StreamExt;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;

    let home = tempfile::tempdir()?;
    let socket = home.path().join("control.sock");
    let mut listener = codex_uds::UnixListener::bind(&socket).await?;
    for reply in [None, Some("refused"), Some("ready")] {
        let server = async {
            let mut probe = accept_async(listener.accept().await?).await?;
            assert_eq!(
                probe.next().await.unwrap()?.to_text()?,
                "transfer:diagnostics"
            );
            let diagnostics = serde_json::json!({"launchEnvironment": reply.is_some()});
            probe
                .send(Message::Text(diagnostics.to_string().into()))
                .await?;
            if let Some(reply) = reply {
                let mut control = accept_async(listener.accept().await?).await?;
                assert_eq!(
                    control.next().await.unwrap()?.to_text()?,
                    "handoff:42:environment/v1"
                );
                control.send(Message::Text("routing".into())).await?;
                control.send(Message::Text(reply.into())).await?;
            }
            anyhow::Ok(())
        };
        let (result, served) = tokio::join!(mirror_environment(&socket, 42), server);
        served?;
        match reply {
            None => assert!(result?.is_none()),
            Some("ready") => assert!(result?.is_some()),
            Some(_) => assert!(result.is_err()),
        }
    }
    Ok(())
}
