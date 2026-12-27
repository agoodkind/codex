//! [ag] Queued input takes priority over transcript shortcuts in both terminal modes.

use super::*;
use crate::app::owned_transcript::tests::attach_thread;
use crate::app::owned_transcript::tests::user_cell;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_empty_enter_interrupts_the_active_turn_after_resume() -> Result<()> {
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
    let mut server =
        boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    boxed_future!(app.handle_tui_event(
        &mut tui,
        &mut server,
        TuiEvent::Key(KeyCode::Enter.into())
    ))
    .await?;
    assert!(std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::Interrupt)));
    assert!(app.chat_widget.has_queued_follow_up_messages());
    app.chat_widget.handle_server_notification(
        turn_completed_notification(id, "resumed", TurnStatus::Interrupted),
        None,
    );
    let Op::UserTurn { items, .. } = next_user_turn_op(&mut ops) else {
        panic!("expected a user turn");
    };
    assert!(matches!(items.as_slice(), [UserInput::Text { text, .. }] if text == "follow-up"));
    assert!(!app.chat_widget.has_queued_follow_up_messages());
    server.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn ag_empty_composer_handles_queue_keys_before_transcript_navigation() -> Result<()> {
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
