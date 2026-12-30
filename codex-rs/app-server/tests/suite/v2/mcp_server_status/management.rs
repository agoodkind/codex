//! [ag] Exercise configuration publication in two loaded projects.
use super::*;
use codex_app_server_protocol::McpManageAction;
use codex_app_server_protocol::McpManageParams;
use codex_app_server_protocol::McpManageResponse;
use codex_app_server_protocol::McpManageTarget;
use pretty_assertions::assert_eq;

async fn manage(
    app: &mut TestAppServer,
    thread: &str,
    action: McpManageAction,
    targets: Vec<McpManageTarget>,
) -> Result<McpManageResponse> {
    Ok(app
        .request(|request_id| ClientRequest::McpServerManage {
            request_id,
            params: McpManageParams {
                thread_id: thread.to_owned(),
                action,
                targets,
            },
        })
        .await?)
}

#[tokio::test]
async fn ag_mcp_menu_applies_project_overrides_and_reconnects_exact_servers() -> Result<()> {
    use McpManageAction::*;
    let model = create_mock_responses_server_sequence_unchecked(Vec::new()).await;
    let (host, task) = start_mcp_server("look-up", None).await?;
    let home = TempDir::new()?;
    mock_responses_config(&model.uri())
        .with_extra_config(&format!(
            "[mcp_servers.docs]\nurl = \"{host}/mcp\"\nenabled = false\n"
        ))
        .write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized()
        .await?;
    let a = TempDir::new()?;
    let b = TempDir::new()?;
    let mut ids = vec![];
    for cwd in [a.path(), b.path()] {
        ids.push(
            app.start_thread(ThreadStartParams {
                cwd: Some(cwd.display().to_string()),
                ..Default::default()
            })
            .await?
            .thread
            .id,
        );
    }
    let row = |r: McpManageResponse| {
        r.servers
            .into_iter()
            .find(|s| s.target.name == "docs")
            .expect("configured server")
    };
    let original = row(manage(&mut app, &ids[0], List, vec![]).await?);
    assert!(!original.enabled);
    let targets = vec![original.target];
    for (action, states) in [
        (EnableProject, [true, false]),
        (EnableUser, [true, true]),
        (DisableProject, [false, true]),
        (Inherit, [true, true]),
    ] {
        let result = manage(&mut app, &ids[0], action, targets.clone()).await?;
        assert!(result.errors.is_empty(), "{result:?}");
        for (id, enabled) in ids.iter().zip(states) {
            let server = row(manage(&mut app, id, List, vec![]).await?);
            assert_eq!(server.enabled, enabled);
        }
    }
    for (action, count) in [(Reconnect, 1), (ReconnectLoaded, 2)] {
        let result = manage(&mut app, &ids[0], action, targets.clone()).await?;
        assert!(result.errors.is_empty(), "{result:?}");
        assert!(result.messages[0].contains(&format!("in {count} chat")));
    }
    let mut stale = targets;
    stale[0].revision.clear();
    assert!(
        !manage(&mut app, &ids[0], DisableUser, stale)
            .await?
            .errors
            .is_empty()
    );
    assert!(row(manage(&mut app, &ids[0], List, vec![]).await?).enabled);
    task.abort();
    Ok(())
}
