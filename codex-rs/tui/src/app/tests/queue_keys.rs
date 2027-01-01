//! [ag] Queued input takes priority over transcript shortcuts in both terminal modes.

use super::*;
use crate::app::owned_transcript::tests::attach_thread;
use crate::app::owned_transcript::tests::user_cell;
use pretty_assertions::assert_eq;

// On macOS, Codex lets only one terminal at a time redirect the process's standard error.
#[cfg(target_os = "macos")]
static TERMINAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn ag_queue_shortcuts_target_the_active_turn_after_resume() -> Result<()> {
    #[cfg(target_os = "macos")]
    let _terminal = TERMINAL.lock().expect("queue test terminal");
    session_lifecycle_requests::run_embedded_tui_scenario("queue-resume", resume_scenario)
}

async fn resume_scenario() -> Result<()> {
    for draft in ["", "draft"] {
        for modifiers in [KeyModifiers::NONE, KeyModifiers::CONTROL] {
            boxed_future!(resume_key(draft, modifiers)).await?;
        }
    }
    Ok(())
}

async fn resume_key(draft: &str, modifiers: KeyModifiers) -> Result<()> {
    let (mut app, _events, mut ops) = boxed_future!(make_test_app_with_channels()).await;
    let id = ThreadId::new();
    attach_thread(&mut app, id);
    app.ensure_thread_channel(id)
        .store
        .lock()
        .await
        .set_active_turn_id("resumed".into());
    app.chat_widget.set_queue_autosend_suppressed(true);
    assert!(app.chat_widget.queue_user_message_with_options(
        "follow-up".into(),
        crate::bottom_pane::QueuedInputAction::Plain,
        Vec::new(),
    ));
    app.chat_widget.set_queue_autosend_suppressed(false);
    app.chat_widget.apply_external_edit(draft.into());
    let mut server =
        boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    boxed_future!(app.handle_tui_event(
        &mut tui,
        &mut server,
        TuiEvent::Key(KeyEvent::new(KeyCode::Enter, modifiers))
    ))
    .await?;
    let interrupt = modifiers == KeyModifiers::CONTROL;
    if interrupt {
        assert!(std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::Interrupt)));
        assert!(app.chat_widget.has_queued_follow_up_messages());
        app.chat_widget.handle_server_notification(
            turn_completed_notification(id, "resumed", TurnStatus::Interrupted),
            None,
        );
    }
    let Op::UserTurn { items, .. } = next_user_turn_op(&mut ops) else {
        panic!("expected a user turn");
    };
    let expected = match (interrupt, draft.is_empty()) {
        (_, true) => "follow-up",
        (true, false) => "follow-up\ndraft",
        (false, false) => "draft",
    };
    assert!(matches!(items.as_slice(), [UserInput::Text { text, .. }] if text == expected));
    assert_eq!(
        app.chat_widget.has_queued_follow_up_messages(),
        !interrupt && !draft.is_empty()
    );
    server.shutdown().await?;
    Ok(())
}

#[test]
fn ag_empty_composer_handles_queue_keys_before_transcript_navigation() -> Result<()> {
    #[cfg(target_os = "macos")]
    let _terminal = TERMINAL.lock().expect("queue test terminal");
    session_lifecycle_requests::run_embedded_tui_scenario("queue-navigation", navigation_scenario)
}

async fn navigation_scenario() -> Result<()> {
    for owned in [false, true] {
        let (mut app, _events, mut ops) = boxed_future!(make_test_app_with_channels()).await;
        attach_thread(&mut app, ThreadId::new());
        app.transcript_cells = vec![user_cell("previous question")];
        let mut server =
            boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
        let mut tui = crate::tui::test_support::make_test_tui()?;
        tui.set_owned_screen(owned)?;
        for code in [KeyCode::Esc, KeyCode::Enter] {
            app.chat_widget.set_queue_autosend_suppressed(true);
            assert!(app.chat_widget.queue_user_message_with_options(
                "follow-up".into(),
                crate::bottom_pane::QueuedInputAction::Plain,
                Vec::new(),
            ));
            app.chat_widget.set_queue_autosend_suppressed(false);
            boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(code.into())))
                .await?;
            assert!(!app.backtrack.primed);
            assert!(!app.backtrack.overlay_preview_active);
            assert!(!app.chat_widget.has_queued_follow_up_messages());
            if code == KeyCode::Esc {
                assert_eq!(app.chat_widget.composer_text_with_pending(), "follow-up");
                app.chat_widget.apply_external_edit(String::new());
            }
        }
        let turns = std::iter::from_fn(|| ops.try_recv().ok())
            .filter(|op| matches!(op, Op::UserTurn { .. }))
            .count();
        assert_eq!(turns, 1);
        tui.set_owned_screen(false)?;
        server.shutdown().await?;
    }
    Ok(())
}
