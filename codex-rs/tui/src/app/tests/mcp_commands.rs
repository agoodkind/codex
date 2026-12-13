//! [ag] Check that selecting a prompt submits instructions and the original draft together.

use super::*;
use crossterm::event::KeyCode;
use pretty_assertions::assert_eq;
use serde_json::json;

#[tokio::test]
async fn ag_mcp_picker_submits_prompt_instructions() -> Result<()> {
    let (mut app, mut events, mut ops) = make_test_app_with_channels().await;
    let thread_id = ThreadId::new();
    app.configure_test_thread(thread_id);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?;
    let proxy = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let socket = tokio_tungstenite::accept_async(stream).await?;
        disconnect::serve_reconnect_requests(socket, |request| async move {
            let params = request.params.unwrap();
            assert_eq!(params["threadId"], thread_id.to_string());
            let result = match request.method.as_str() {
                "mcpServer/command/list" => json!({"commands":[{
                    "server":"tack","name":"tack_getting_started","description":"Orientation",
                    "skillUri":null,"arguments":[]
                }]}),
                "mcpServer/command/resolve" => {
                    assert_eq!(params["server"], "tack");
                    assert_eq!(params["name"], "tack_getting_started");
                    json!({"text":"Orientation guide"})
                }
                _ => panic!("Unexpected method {}", request.method),
            };
            Some(json!({"result":result}))
        })
        .await
    });
    let server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        crate::connect_remote_app_server(endpoint).await?,
        crate::app_server_session::ThreadParamsMode::Embedded,
    );
    let handle = server.request_handle();
    app.chat_widget.refresh_mcp_commands(handle);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if let AppEvent::McpCommandsLoaded { request_id, result } = events.recv().await.unwrap()
            {
                assert!(
                    result
                        .as_ref()
                        .unwrap()
                        .iter()
                        .any(|c| c.server == "tack" && c.name == "tack_getting_started")
                );
                app.chat_widget.on_mcp_commands_loaded(request_id, result);
                break;
            }
        }
        app.chat_widget.handle_paste("$tack".to_owned());
        let display = render_bottom_popup(&app.chat_widget, 120);
        assert!(display.contains("[MCP Prompt]"));
        assert!(display.contains("tack:tack_getting_started"));
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        assert_eq!(
            app.chat_widget.composer_text_with_pending().trim(),
            "$tack:tack_getting_started"
        );
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        loop {
            if let AppEvent::ImagesPrepared(id) = events.recv().await.unwrap() {
                app.chat_widget.on_images_prepared(id);
                break;
            }
        }
        while let Some(op) = ops.recv().await {
            if let Op::UserTurn { items, .. } = op {
                let texts: Vec<_> = items
                    .iter()
                    .filter_map(|item| match item {
                        codex_app_server_protocol::UserInput::Text { text, .. } => {
                            Some(text.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                assert!(texts.iter().any(|text| text.contains("Orientation guide")));
                assert!(texts.contains(&"$tack:tack_getting_started"));
                return;
            }
        }
        panic!("missing turn");
    })
    .await?;

    server.shutdown().await?;
    proxy.await??;
    Ok(())
}
