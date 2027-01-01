use super::*;
use crate::app_server_session::ThreadParamsMode;
use crate::backend_id::BackendId;
use crate::get_login_status;
use crate::legacy_core::config::ConfigBuilder;
use crate::startup_draft::tests::quiet_startup_test_pump;
use crate::tui::test_support::make_test_tui;
use codex_app_server_client::AppServerClient;
use codex_app_server_client::CloudClient;
use codex_app_server_client::CloudCommand;
use codex_app_server_client::CloudOperation;
use codex_app_server_protocol::JSONRPCErrorError;
use codex_config::LoaderOverrides;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::time::Duration;
use tokio::time::timeout;

fn verified(user: &str, workspace: &str) -> serde_json::Value {
    json!({
        "account": {"type":"chatgpt", "email":null, "planType":"pro"},
        "requiresOpenaiAuth": true,
        "userId":user,
        "workspaceRouting": {
            "chatgptAccountId": workspace,
            "backendOrigin":"https://example.com",
            "accountRoutingOverride":"NO_CONSTRAINT",
        },
    })
}

fn failure(delay: u64) -> JSONRPCErrorError {
    JSONRPCErrorError {
        code: -32603,
        message: "workspace routing discovery failed".into(),
        data: Some(json!({"reason": "workspaceNetworkUnavailable", "retryAfterMs": delay})),
    }
}

fn account_read(command: &CloudCommand, prefix: &str) {
    let CloudOperation::Request(request) = &command.operation else {
        panic!("expected account/read");
    };
    assert!(
        matches!(request.as_ref(), ClientRequest::GetAccount { request_id: RequestId::String(id), params }
        if id.starts_with(prefix) && !params.refresh_token)
    );
}

#[tokio::test]
async fn ag_local_login_finishes_before_workspace_verification() -> color_eyre::Result<()> {
    let home = tempfile::tempdir()?;
    let config = ConfigBuilder::default()
        .loader_overrides(LoaderOverrides::without_managed_config_for_tests())
        .codex_home(home.path().to_path_buf())
        .build()
        .await?;
    tokio::time::pause();
    let (client, mut commands, _events) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        BackendId::new(),
        AppServerClient::Cloud(client),
        ThreadParamsMode::Embedded,
    );
    let mut tui = make_test_tui()?;
    let mut pump = quiet_startup_test_pump();
    let startup = pump.run_with_workspace_retry(&mut tui, get_login_status(&mut server, &config));
    let (result, ()) = tokio::join!(timeout(Duration::from_millis(100), startup), async {
        let request = commands.recv().await.unwrap();
        account_read(&request, "local-startup-account-");
        let mut cached = verified("user", "workspace");
        cached["workspaceRouting"] = serde_json::Value::Null;
        request.response.send(Ok(Ok(cached))).unwrap();

        let request = commands.recv().await.unwrap();
        let CloudOperation::Request(operation) = request.operation else {
            panic!("expected the active account session");
        };
        assert!(matches!(
            *operation,
            ClientRequest::AccountSessionsList {
                request_id: RequestId::String(id),
                params
            } if id.starts_with("local-startup-sessions-") && !params.refresh_workspace_metadata
        ));
        request
            .response
            .send(Ok(Ok(json!({
                "activeSessionId": "login",
                "sessions": [{
                    "sessionId":"login",
                    "isActive":true,
                    "userId":"user",
                    "selectedWorkspaceAccountId":"workspace",
                    "lastUsedAt":0,
                    "workspaces":[],
                }],
            }))))
            .unwrap();
    });
    let (_, account) = result???;
    assert!(account.workspace_routing.is_none());
    let mut watch = server.workspace_check().expect("workspace verification");
    assert_eq!(watch.borrow().status, WorkspaceStatus::Waiting);
    assert_eq!(server.chatgpt_identity, None);

    let mut request = timeout(Duration::from_millis(10), commands.recv())
        .await?
        .unwrap();
    for delay in [1000, 2000, 15_000, 15_000] {
        account_read(&request, "startup-account-");
        let start = tokio::time::Instant::now();
        request.response.send(Ok(Err(failure(delay)))).unwrap();
        request = timeout(Duration::from_millis(delay + 10), commands.recv())
            .await?
            .unwrap();
        assert!(start.elapsed() >= Duration::from_millis(delay));
        assert_eq!(watch.borrow().status, WorkspaceStatus::Waiting);
    }
    request
        .response
        .send(Ok(Ok(verified("user", "workspace"))))
        .unwrap();
    timeout(Duration::from_millis(10), watch.changed()).await??;
    let ready = watch.borrow().clone();
    assert_eq!(ready.status, WorkspaceStatus::Ready);
    server.adopt_verified_workspace(&ready);
    assert_eq!(
        server.chatgpt_identity,
        Some(("user".into(), "workspace".into()))
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_workspace_verification_rejects_changed_identity_and_invalid_delays()
-> color_eyre::Result<()> {
    for response in [
        Ok(verified("other", "workspace")),
        Ok(verified("user", "other")),
        Err(failure(0)),
        Err(failure(15_001)),
    ] {
        let (client, mut commands, _events) = CloudClient::channel(1);
        let handle = AppServerClient::Cloud(client).request_handle();
        let mut watch = WorkspaceCheck {
            user: "user".into(),
            workspace: "workspace".into(),
            status: WorkspaceStatus::Waiting,
        }
        .start(handle);
        let request = timeout(Duration::from_millis(10), commands.recv())
            .await?
            .unwrap();
        request.response.send(Ok(response)).unwrap();
        timeout(Duration::from_millis(10), watch.changed()).await??;
        assert!(matches!(watch.borrow().status, WorkspaceStatus::Failed(_)));
        assert_eq!(watch.borrow().workspace, "workspace");
        assert_eq!(watch.borrow().user, "user");
        assert!(commands.is_empty());
    }
    Ok(())
}

#[test]
fn ag_saved_workspace_must_match_the_cached_user_and_allowed_workspaces() -> color_eyre::Result<()>
{
    let saved: AccountSessionsResponse = serde_json::from_value(json!({
        "activeSessionId":"login",
        "sessions":[{"sessionId":"login","isActive":true,"userId":"user","selectedWorkspaceAccountId":"workspace","lastUsedAt":0,"workspaces":[]}],
    }))?;
    let cached = serde_json::from_value(verified("user", "workspace"))?;
    let other = serde_json::from_value(verified("other", "workspace"))?;
    assert!(policy::verify_saved(saved.clone(), &other, None, None).is_err());
    assert!(policy::verify_saved(saved.clone(), &cached, Some(&["other".into()]), None).is_err());
    assert!(matches!(
        policy::verify_saved(saved, &cached, Some(&["workspace".into()]), None)?,
        policy::Verification::Start(_)
    ));
    Ok(())
}
