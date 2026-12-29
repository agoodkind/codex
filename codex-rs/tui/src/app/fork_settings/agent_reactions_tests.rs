//! [ag] Check the active and parked chats after changing the reaction preference.

use super::*;
use crate::app::test_support::make_test_app;
use crate::chatwidget::ChatWidget;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_agent_reactions_update_open_chats_and_persist() -> color_eyre::Result<()> {
    let mut app = Box::pin(make_test_app()).await;
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.bind_thread_view(Some(ThreadId::new()));
    let side = app.thread_view_key(ThreadId::new());
    let widget = ChatWidget::new_with_app_event(app.chatwidget_init_for_forked_or_resumed_thread(
        &mut tui,
        app.config.clone(),
        /*initial_user_message*/ None,
    ));
    app.insert_attached_widget(side, widget, app.task_root);
    assert!(app.local_settings.tui.agent_reactions);
    for (value, enabled, label) in [("false", false, "Off"), ("true", true, "On")] {
        app.persist_fork_preference(&mut server, Page::AgentReactions, Some(value), false)
            .await?;
        let (saved, _) = app.load_local_settings().await?;
        assert_eq!(saved.tui.agent_reactions, enabled);
        let menu = fork::menu(Page::AgentReactions, &app.local_settings);
        assert_eq!(menu.items[menu.initial_selected_idx.unwrap()].name, label);
        for (_, view) in app.thread_views.iter_mut() {
            assert_eq!(view.chat_widget.local_settings.tui.agent_reactions, enabled);
            assert_eq!(view.chat_widget.config_panel_tui.agent_reactions, enabled);
        }
    }
    Ok(())
}
