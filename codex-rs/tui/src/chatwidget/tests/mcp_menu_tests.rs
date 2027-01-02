use super::*;
use crate::chatwidget::mcp_menu::Event;
use crate::chatwidget::mcp_menu::Intent;
use codex_app_server_protocol::McpManageAction;

#[tokio::test]
async fn ag_mcp_commands_work_in_main_and_side_chats() {
    for side in [false, true] {
        for (command, expected) in [
            ("/mcp", Intent::Refresh),
            ("/reload mcp", Intent::Reload(false)),
            ("/reload skills", Intent::Reload(true)),
            (
                "/mcp enable docs",
                Intent::Typed(McpManageAction::EnableProject, "docs".into()),
            ),
            (
                "/mcp disable all",
                Intent::Typed(McpManageAction::DisableProject, "all".into()),
            ),
            (
                "/mcp reconnect docs",
                Intent::Typed(McpManageAction::Reconnect, "docs".into()),
            ),
        ] {
            let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
            chat.thread_id = Some(ThreadId::new());
            chat.set_side_conversation_active(side);
            chat.bottom_pane
                .set_composer_text(command.to_string(), Vec::new(), Vec::new());
            chat.handle_key_event(crossterm::event::KeyCode::Enter.into());
            let event = std::iter::from_fn(|| events.try_recv().ok()).find_map(|e| match e {
                AppEvent::McpMenu(event) if matches!(*event, Event::Intent(_)) => Some(*event),
                _ => None,
            });
            let Some(Event::Intent(intent)) = event else {
                panic!("Missing menu action for {command}")
            };
            match (intent, expected) {
                (Intent::Refresh, Intent::Refresh) => {
                    assert!(render_bottom_popup(&chat, 80).contains("MCP servers"))
                }
                (Intent::Reload(skills), Intent::Reload(expected)) => assert_eq!(skills, expected),
                (Intent::Typed(action, name), Intent::Typed(expected, target)) => {
                    assert_eq!((action, name), (expected, target))
                }
                other => panic!("Wrong command: {other:?}"),
            }
            assert!(ops.try_recv().is_err());
        }
    }
}

use codex_app_server_client::AppServerClient;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_client::CloudClient;
use codex_app_server_client::CloudOperation;
use codex_app_server_protocol::McpManageTarget;
use crossterm::event::KeyCode;
use serde_json::json;

async fn dispatch_menu(
    chat: &mut ChatWidget,
    events: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    handle: &AppServerRequestHandle,
) {
    while let Some(event) = events.recv().await {
        if let AppEvent::McpMenu(event) = event {
            chat.handle_mcp_menu(*event, handle.clone());
            return;
        }
    }
    panic!("Missing MCP event");
}

fn server(enabled: bool) -> serde_json::Value {
    let status = if enabled { "connected" } else { "disabled" };
    json!({
        "target": {"name":"docs","revision":"v1"},
        "source":"User","enabled":enabled,"userEnabled":enabled,
        "enterprise":false,"oauth":false,"status":status
    })
}

#[tokio::test(start_paused = true)]
async fn ag_mcp_save_blocks_input_until_refresh_and_keeps_the_selected_setting() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    let (client, mut requests, _notifications) = CloudClient::channel(8);
    let handle = AppServerClient::Cloud(client).request_handle();
    chat.open_mcp_menu("");
    dispatch_menu(&mut chat, &mut events, &handle).await;
    requests
        .recv()
        .await
        .unwrap()
        .response
        .send(Ok(Ok(json!({
            "servers":[server(false)],"messages":[],"errors":[]
        }))))
        .unwrap();
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let stale = requests.recv().await.unwrap();
    let stale_catalog = requests.recv().await.unwrap();
    chat.handle_key_event(KeyCode::Enter.into());
    dispatch_menu(&mut chat, &mut events, &handle).await;
    for _ in 0..3 {
        chat.handle_key_event(KeyCode::Down.into());
    }
    chat.handle_key_event(KeyCode::Enter.into());
    dispatch_menu(&mut chat, &mut events, &handle).await;
    assert!(render_bottom_popup(&chat, 100).contains("Confirm"));
    chat.handle_key_event(KeyCode::Down.into());
    chat.handle_key_event(KeyCode::Enter.into());
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let save = requests.recv().await.unwrap();
    for key in [KeyCode::Enter, KeyCode::Esc, KeyCode::Enter] {
        chat.handle_key_event(key.into());
    }
    for request in [stale, stale_catalog] {
        request
            .response
            .send(Ok(Ok(json!({"data":[],"commands":[]}))))
            .unwrap();
    }
    dispatch_menu(&mut chat, &mut events, &handle).await;
    assert!(render_bottom_popup(&chat, 100).contains("Saving settings for docs"));
    assert!(requests.try_recv().is_err());
    save.response
        .send(Ok(Ok(
            json!({"servers":[],"messages":["Enabled docs."],"errors":[]}),
        )))
        .unwrap();
    dispatch_menu(&mut chat, &mut events, &handle).await;
    assert!(render_bottom_popup(&chat, 100).contains("Refreshing MCP status"));
    requests
        .recv()
        .await
        .unwrap()
        .response
        .send(Ok(Ok(json!({
            "servers":[server(true)],"messages":[],"errors":[]
        }))))
        .unwrap();
    dispatch_menu(&mut chat, &mut events, &handle).await;
    assert!(render_bottom_popup(&chat, 100).contains("Refreshing MCP status"));
    for _ in 0..2 {
        requests
            .recv()
            .await
            .unwrap()
            .response
            .send(Ok(Ok(json!({"data":[],"commands":[]}))))
            .unwrap();
    }
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let screen = render_bottom_popup(&chat, 100);
    assert!(screen.contains("Connected"), "{screen}");
    for (above, below) in [
        ("Connected", "View tools"),
        ("Configuration and diagnostics", "Reconnect in this chat"),
        ("Reconnect in all loaded chats", "Enable in this project"),
        ("› Disable for all projects", "Back"),
    ] {
        let mut lines = screen.lines().skip_while(|line| !line.contains(above));
        assert!(lines.next().is_some(), "{screen}");
        assert_eq!(lines.next(), Some(""), "{screen}");
        assert!(
            lines.next().is_some_and(|line| line.trim() == below),
            "{screen}"
        );
    }
    assert!(screen.contains("Enabled docs."), "{screen}");
    for key in ['/', 'i', 'n'] {
        chat.handle_key_event(KeyCode::Char(key).into());
    }
    let filtered = render_bottom_popup(&chat, 100);
    let rows: Vec<_> = filtered.lines().map(str::trim).collect();
    let status = rows
        .iter()
        .position(|line| line.contains("Connected"))
        .unwrap();
    assert_eq!(
        &rows[status + 1..status + 4],
        &["", "Search › in", ""],
        "{filtered}"
    );
    assert!(
        rows[status + 4].contains("Reconnect in this chat"),
        "{filtered}"
    );
    chat.handle_key_event(KeyCode::Esc.into());
    let closed = render_bottom_popup(&chat, 100);
    assert!(!closed.contains("Search ›"), "{closed}");
    assert!(
        closed
            .lines()
            .nth(status + 2)
            .is_some_and(|line| line.contains("View tools")),
        "{closed}"
    );
    assert!(requests.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn ag_mcp_refresh_timeout_retries_only_the_read() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    let (client, mut requests, _notifications) = CloudClient::channel(4);
    let handle = AppServerClient::Cloud(client).request_handle();
    chat.open_mcp_menu("");
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let old = requests.recv().await.unwrap();
    let target = McpManageTarget {
        name: "docs".into(),
        environment_id: None,
        plugin_id: None,
        revision: "v1".into(),
    };
    let action = Intent::Run(McpManageAction::EnableUser, vec![target]);
    chat.handle_mcp_menu(Event::Intent(action.clone()), handle.clone());
    chat.handle_mcp_menu(Event::Intent(action), handle.clone());
    requests
        .recv()
        .await
        .unwrap()
        .response
        .send(Ok(Ok(
            json!({"servers":[],"messages":["Enabled docs."],"errors":[]}),
        )))
        .unwrap();
    dispatch_menu(&mut chat, &mut events, &handle).await;
    old.response
        .send(Ok(Ok(json!({"servers":[],"messages":[],"errors":[]}))))
        .unwrap();
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let _slow = requests.recv().await.unwrap();
    tokio::time::advance(std::time::Duration::from_secs(31)).await;
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let screen = render_bottom_popup(&chat, 90);
    assert!(screen.contains("Enabled docs."), "{screen}");
    assert!(screen.contains("Try Again"), "{screen}");
    chat.handle_key_event(KeyCode::Enter.into());
    dispatch_menu(&mut chat, &mut events, &handle).await;
    let CloudOperation::Request(request) = requests.recv().await.unwrap().operation else {
        panic!("Expected MCP status request")
    };
    assert!(
        matches!(*request, codex_app_server_protocol::ClientRequest::McpServerManage { params, .. }
        if params.action == McpManageAction::List)
    );
    assert!(requests.try_recv().is_err());
}
