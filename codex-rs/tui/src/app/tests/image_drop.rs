//! [ag] Simulate a terminal that reports the final drop cell independently of mouse focus.

use super::agents_navigation_tests::start_agent_thread_pair;
use super::view_routing_tests::live_app;
use super::*;
use crate::app_server_session::SideChatStorage;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::DynamicImage;
use image::ImageFormat;
use pretty_assertions::assert_eq;
use std::io::Cursor;

#[test]
fn ag_image_drop_focuses_the_chat_under_the_pointer() -> Result<()> {
    session_lifecycle_requests::run_embedded_tui_scenario("chat-image-drop", async || {
        for storage in [SideChatStorage::Attached, SideChatStorage::Temporary] {
            check_image_drop(storage).await?;
        }
        Ok(())
    })
}

async fn check_image_drop(storage: SideChatStorage) -> Result<()> {
    let (mut app, mut tui, mut server, mut events) = boxed_future!(live_app()).await?;
    enable_side_retention(&mut app)?;
    app.local_settings.tui.animations = false;
    tui.set_owned_screen(/*owned*/ true)?;
    let (main, side) = start_agent_thread_pair(&mut app, &mut server).await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    app.threads.side_threads.insert(
        side,
        SideThreadState {
            storage,
            ..SideThreadState::new(main)
        },
    );
    app.chat_widget.insert_str("main.");
    app.chat_widget.set_composer_cursor(4);
    app.select_agent_thread(&mut tui, &mut server, side).await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    app.chat_widget.insert_str("side.");
    app.chat_widget.set_composer_cursor(4);

    let mut png = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(2, 2).write_to(&mut png, ImageFormat::Png)?;
    let payload = format!("t=r:x=1;{}", STANDARD.encode(png.into_inner()));
    macro_rules! receive {
        ($frame:expr) => {{
            let mut output = Vec::new();
            boxed_future!(app.receive_image_drop(&mut tui, &mut server, $frame, &mut output))
                .await?;
            output
        }};
    }
    for (width, thread, name, peer, other) in [
        (144, main, "main", side, "side."),
        (112, side, "side", main, "main[Image #1] caption."),
    ] {
        let size = Size::new(width, 24);
        tui.terminal = crate::tui::Terminal::with_screen_size_and_cursor_position_for_test(
            ratatui::backend::CrosstermBackend::new(std::io::stdout()),
            size,
            Default::default(),
        );
        let frame = side_frame(&mut app, &mut tui, size)?;
        let panes = app.conversation_frame.side_pane().expect("visible split");
        let x = panes.passive.x + 3;
        let y = if thread == main {
            3
        } else {
            frame
                .lines()
                .position(|line| line.contains("side."))
                .expect("side draft")
        };
        let hover = format!("t=m:x={}:y=3:o=1;image/png", panes.focused.x + 3);
        let divider = format!("t=M:x={}:y=3:o=1;image/png", panes.divider);
        let release = format!("t=M:x={x}:y={y}:o=1;image/png");
        assert_eq!(receive!(divider.as_bytes()), b"\x1b]72;t=r:o=0\x1b\\");
        receive!(hover.as_bytes());
        assert_eq!(app.current_displayed_thread_id(), Some(peer));
        receive!(release.as_bytes());
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        assert_eq!(app.current_displayed_thread_id(), Some(thread));
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        app.chat_widget.insert_str(" caption");
        receive!(payload.as_bytes());
        assert_eq!(receive!(b"t=r:x=1"), b"\x1b]72;t=r:o=1\x1b\\");
        assert_eq!(
            app.chat_widget.composer_text_with_pending(),
            format!("{name}[Image #1] caption.")
        );
        assert_eq!(
            app.view_for_thread(peer)
                .unwrap()
                .chat_widget
                .composer_text_with_pending(),
            other
        );

        if thread == side {
            // A new selection before the last packet must discard the unfinished drop.
            side_frame(&mut app, &mut tui, size)?;
            receive!(release.as_bytes());
            receive!(payload.as_bytes());
            app.toggle_side_conversation(&mut tui, &mut server).await?;
            drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
            assert_eq!(receive!(b"t=r:x=1"), b"\x1b]72;t=r:o=0\x1b\\");
            assert_eq!(app.current_displayed_thread_id(), Some(main));
            assert_eq!(app.chat_widget.composer_text_with_pending(), other);
            assert_eq!(
                app.view_for_thread(side)
                    .unwrap()
                    .chat_widget
                    .composer_text_with_pending(),
                "side[Image #1] caption."
            );
        }
    }
    server.shutdown().await?;
    Ok(())
}
