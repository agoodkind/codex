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
