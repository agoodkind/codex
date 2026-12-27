use super::*;
use crate::backend_id::BackendId;
use assert_matches::assert_matches;
use codex_app_server_client::CloudClient;
use codex_app_server_client::CloudOperation;
use pretty_assertions::assert_eq;
use serde_json::json;

#[tokio::test]
async fn ag_daemon_bootstrap_only_retries_unsupported_methods() {
    for (code, message, unsupported) in [
        (-32601, "Method not found", true),
        (-32600, "unknown variant `tui/bootstrap`", true),
        (-32600, "Provider blocked by policy", false),
        (-32603, "Cannot load workspace settings", false),
    ] {
        let (client, mut commands, _events) = CloudClient::channel(1);
        let mut server = AppServerSession::new(
            BackendId::new(),
            AppServerClient::Cloud(client),
            ThreadParamsMode::Embedded,
        );
        let mut account = None;
        let (result, ()) = tokio::join!(
            server.prepare_daemon_startup(Path::new("/project"), true, &mut account),
            async {
                let command = commands.recv().await.unwrap();
                command
                    .response
                    .send(Ok(Err(JSONRPCErrorError {
                        code,
                        message: message.to_string(),
                        data: None,
                    })))
                    .unwrap();
            }
        );
        if unsupported {
            assert!(result.unwrap().is_none());
        } else {
            assert!(result.unwrap_err().to_string().contains(message));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn ag_daemon_bootstrap_opens_warm_picker_without_discovery() -> Result<()> {
    let (client, mut commands, _events) = CloudClient::channel(4);
    let mut server = AppServerSession::new(
        BackendId::new(),
        AppServerClient::Cloud(client),
        ThreadParamsMode::Embedded,
    );
    let mut account = None;
    let (entry, ()) = tokio::join!(
        server.prepare_daemon_startup(Path::new("/project"), true, &mut account),
        async {
            let command = commands.recv().await.unwrap();
            let CloudOperation::Request(request) = command.operation else {
                panic!("expected startup request")
            };
            assert_matches!(*request, ClientRequest::TuiBootstrap { params, .. }
                if params.cwd == "/project" && params.include_layers && params.include_account);
            let response = json!({
                "settings": {"config": {"model": "original"}, "origins": {}, "layers": []},
                "requirements": {"requirements": null},
                "account": {"account": null, "requiresOpenaiAuth": false},
                "hooks": {"data": [{"cwd": "/project", "hooks": [], "warnings": ["check"], "errors": []}]},
                "modes": {"data": []},
                "providers": {
                    "defaultProviderId":"openai", "canChangeDefault":true, "supportsProviderSwitch":true,
                    "data": [
                        {"id":"openai","name":"OpenAI","canEdit":false,"settings":{"type":"openai"}},
                        {"id":"gemini","name":"Gemini","canEdit":true,"settings":{"type":"customGateway",
                            "auth":{"mode":"environmentVariable","envKey":"TEST_KEY"}}}
                    ]
                },
                "models": {"data": [], "nextCursor": null},
                "ready": {"gemini": {"data": [{
                    "id": "Neon", "model": "Neon", "displayName": "Neon", "description": "",
                    "hidden": false, "supportedReasoningEfforts": [],
                    "defaultReasoningEffort": "medium", "isDefault": true
                }], "nextCursor": null}}
            });
            command.response.send(Ok(Ok(response))).unwrap();
        }
    );
    assert_eq!(entry.unwrap().unwrap().warnings, vec!["check"]);
    assert!(server.take_startup_namespace_check(Path::new("/project")));
    assert!(!server.take_startup_namespace_check(Path::new("/project")));
    assert_eq!(
        server
            .take_startup_settings()
            .unwrap()
            .config
            .model
            .as_deref(),
        Some("original")
    );
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let request = Uuid::new_v4();
    assert!(server.open_initial_picker(request, "openai", AppEventSender::new(tx)));
    assert_matches!(events.try_recv(), Ok(AppEvent::ProviderModels { providers, .. }) if providers.len() == 2);
    assert_matches!(events.try_recv(), Ok(AppEvent::ProviderModelsLoaded { provider, result: Ok(models), .. })
        if provider == "gemini" && models[0].model == "Neon");
    assert!(commands.try_recv().is_err());
    Ok(())
}
