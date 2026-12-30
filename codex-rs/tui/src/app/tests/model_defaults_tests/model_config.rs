use super::*;
use crate::chatwidget::tests::render_bottom_popup;
use crate::slash_command::SlashCommand;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_current_model_returns_to_the_opening_command() -> Result<()> {
    for command in [SlashCommand::Model, SlashCommand::Config] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        app.config.model = Some("gpt-5.5".into());
        app.config.model_reasoning_effort = Some(ReasoningEffortConfig::Medium);
        let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
        let started = server.start_thread(&app.config).await?;
        app.enqueue_primary_thread_session(started.session, started.turns)
            .await?;
        let mut tui = crate::tui::test_support::make_test_tui()?;
        app.chat_widget.dispatch_command(command);
        if command == SlashCommand::Config {
            app.chat_widget.handle_key_event(KeyCode::Char('/').into());
            app.chat_widget.handle_paste("Current model".into());
            app.chat_widget.open_current_model_for_test(&mut events);
            app.chat_widget.handle_key_event(KeyCode::Esc.into());
            let panel = render_bottom_popup(&app.chat_widget, 120);
            assert!(panel.contains("Model providers"), "{panel}");
            assert!(panel.contains("(Medium)"), "{panel}");
            assert!(!panel.contains("Search ›"), "{panel}");
            app.chat_widget.open_current_model_for_test(&mut events);
        }
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        let effort = std::iter::from_fn(|| events.try_recv().ok())
            .find(|event| {
                matches!(
                    event,
                    AppEvent::OpenReasoningPopup { .. } | AppEvent::ScopedModelPicker { .. }
                )
            })
            .expect("choose reasoning effort");
        Box::pin(app.handle_event(&mut tui, &mut server, effort)).await?;
        app.chat_widget.handle_key_event(KeyCode::Down.into());
        app.chat_widget.handle_key_event(KeyCode::Char('s').into());
        while let Ok(event) = events.try_recv() {
            Box::pin(app.handle_event(&mut tui, &mut server, event)).await?;
        }
        assert_eq!(
            app.chat_widget.current_reasoning_effort(),
            Some(ReasoningEffortConfig::High)
        );
        if command == SlashCommand::Model {
            assert!(app.chat_widget.no_modal_or_popup_active());
        } else {
            let panel = render_bottom_popup(&app.chat_widget, 120);
            assert!(
                panel.contains("Current model") && panel.contains("(High)"),
                "{panel}"
            );
        }
        server.shutdown().await?;
    }
    Ok(())
}
