use crate::AppServerTarget;
use crate::daemon_startup::compatibility_warning;
use crate::legacy_core::config::ConfigBuilder;
use codex_app_server_client::RemoteAppServerEndpoint;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ConfigRequirementsReadResponse;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::RequestId;
use codex_config::LoaderOverrides;
use codex_utils_absolute_path::AbsolutePathBuf;
use futures::SinkExt;
use futures::StreamExt;
use serde_json::json;
use tokio::net::UnixListener;
use tokio_tungstenite::tungstenite::Message;

#[tokio::test]
async fn ag_startup_reuses_only_the_checked_daemon_socket() -> color_eyre::Result<()> {
    let home = tempfile::tempdir()?;
    let config = ConfigBuilder::default()
        .codex_home(home.path().to_owned())
        .loader_overrides(LoaderOverrides::without_managed_config_for_tests())
        .build()
        .await?;
    for replaced in [false, true] {
        let path = home.path().join(if replaced { "new" } else { "same" });
        let listener = UnixListener::bind(&path)?;
        let target = AppServerTarget::LocalDaemon {
            endpoint: RemoteAppServerEndpoint::UnixSocket {
                socket_path: AbsolutePathBuf::from_absolute_path(&path)?,
            },
            allow_embedded_fallback: false,
        };
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let JSONRPCMessage::Request(request) = serde_json::from_str(&text).unwrap() else {
                    continue;
                };
                let result = match request.method.as_str() {
                    "initialize" => json!({"userAgent": "daemon-test"}),
                    "configRequirements/read" => json!({"requirements": null}),
                    other => panic!("unexpected request: {other}"),
                };
                let response = json!({"id": request.id, "result": result});
                socket
                    .send(Message::Text(response.to_string().into()))
                    .await
                    .unwrap();
            }
        });
        let mut checked = None;
        let warning = compatibility_warning(&target, &config, &[], &mut checked).await?;
        assert!(warning.is_none());
        let daemon = checked.expect("the compatibility check should keep its connection");
        if replaced {
            std::fs::rename(&path, home.path().join("old"))?;
            let _replacement = UnixListener::bind(&path)?;
            assert!(daemon.into_current(&target).is_none());
        } else {
            let client = daemon.into_current(&target).expect("same daemon");
            let response: ConfigRequirementsReadResponse = client
                .request_handle()
                .request_typed(ClientRequest::ConfigRequirementsRead {
                    request_id: RequestId::String("startup".into()),
                    params: None,
                })
                .await?;
            assert!(response.requirements.is_none());
            client.shutdown().await?;
        }
        server.await?;
    }
    Ok(())
}
