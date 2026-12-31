use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_prompt_hook_context_only_sends_user_selected_local_values() -> Result<()> {
    let home = tempfile::tempdir()?;
    std::fs::write(
        home.path().join("config.toml"),
        "[tui.prompt_hooks]\nshare_env = ['CARGO_PKG_NAME']\n",
    )?;
    let config = build_config(&home).await;
    for mode in [
        ThreadParamsMode::Embedded,
        ThreadParamsMode::Remote,
        ThreadParamsMode::Cloud,
    ] {
        let (client, mut commands, _events) = codex_app_server_client::CloudClient::channel(1);
        let mut session = AppServerSession::new(
            crate::backend_id::BackendId::new(),
            AppServerClient::Cloud(client),
            mode,
        )
        .with_local_config(&config)
        .request_view();
        let (_, params) = tokio::join!(
            session.turn_start(
                ThreadId::new(),
                "user",
                "first".into(),
                vec![],
                config.cwd.to_path_buf(),
                None,
                None,
                TurnPermissionsOverride::Preserve,
                "test".into(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            async {
                let command = commands.recv().await.expect("turn start");
                let codex_app_server_client::CloudOperation::Request(request) = command.operation
                else {
                    panic!("expected request")
                };
                let ClientRequest::TurnStart { params, .. } = *request else {
                    panic!("expected turn/start")
                };
                drop(command.response);
                params
            },
        );
        let expected = (mode == ThreadParamsMode::Embedded)
            .then(|| HashMap::from([("CARGO_PKG_NAME".into(), env!("CARGO_PKG_NAME").into())]));
        assert_eq!(params.client_context, expected);
    }
    Ok(())
}
