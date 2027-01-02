use super::*;
use crate::history_cell::AgentMarkdownCell;
use crate::history_cell::HistoryCell;
use crate::history_cell::HistoryRenderMode;
use crate::history_cell::McpInvocation;
use crate::history_cell::McpToolCallCell;
use crate::history_cell::new_view_image_tool_call;
use crate::test_support::image_generation_cell;
use crate::test_support::local_image_uri;
use base64::Engine;
use codex_protocol::mcp::CallToolResult;
use codex_utils_absolute_path::AbsolutePathBuf;
use codex_utils_path_uri::LegacyAppPathString;
use ratatui::buffer::Buffer;
use serde_json::json;
use std::time::Duration;

fn screenshot_call(png: &str) -> McpToolCallCell {
    let mut call = McpToolCallCell::new(
        "screenshot".into(),
        McpInvocation {
            server: "browser".into(),
            tool: "screenshot".into(),
            environment_id: None,
            arguments: None,
        },
        false,
    );
    call.complete(
        Duration::ZERO,
        Ok(CallToolResult {
            content: vec![json!({"type": "image", "mimeType": "image/png", "data": png})],
            structured_content: None,
            is_error: None,
            meta: None,
        }),
    );
    call
}

async fn render_image(app: &mut App, tui: &mut Tui, cells: &[Arc<dyn HistoryCell>]) -> Rect {
    app.configure_attachment_previews(true);
    for attempt in 0..2 {
        let (frames, mut requests) = FrameRequester::test_channel();
        let mut frame = tui.terminal.get_frame();
        let view = &mut app.transcript_view;
        view.render(frame.area(), frame.buffer, cells);
        let inline = app.chat_widget.fork.previews.state.fullscreen.is_none();
        if inline {
            frame.image_placements = app.transcript_view.image_placements();
            if let Some(area) = frame.image_placements.first().map(|image| image.area) {
                let TuiEvent::Mouse(pointer) = mouse(MouseEventKind::Moved, area.x, area.y) else {
                    unreachable!()
                };
                app.paint_attachment_controls(&mut frame, &frames, Some(pointer));
                assert!(
                    frame
                        .image_placements
                        .iter()
                        .all(|p| area.intersection(p.area) == p.area)
                );
                let controls = buffer_text(frame.buffer);
                if Corners::small(area) {
                    assert!(controls.contains("Open"));
                    assert!(controls.contains("Full"));
                } else {
                    assert!(controls.contains("Open externally"));
                    assert!(controls.contains("Full screen"));
                }
                assert!(!controls.contains("Remove"));
                return area;
            }
            app.transcript_view
                .request_visible_images(&frames, async { true });
        } else {
            app.paint_attachment_controls(&mut frame, &frames, None);
        }
        if let [image] = frame.image_placements.as_slice() {
            let area = image.area;
            {
                let viewport = frame.area();
                assert_eq!(
                    area,
                    Rect::new(
                        viewport.x,
                        viewport.y + 1,
                        viewport.width,
                        viewport.height - 1
                    )
                );
                let pixels = &image.image.pixels;
                if let Some((width, height)) = app.transcript_view.cell_size {
                    assert_eq!(
                        pixels.dimensions(),
                        (
                            u32::from(area.width) * width,
                            u32::from(area.height) * height
                        )
                    );
                }
                assert_eq!(pixels[(pixels.width() / 2, 0)].0, [0, 0, 0, 255]);
                let controls = buffer_text(frame.buffer);
                assert!(controls.contains("← Close"));
                assert!(controls.contains("Open externally (O) →"));
                assert!(!controls.contains("Remove"));
                return area;
            }
        }
        assert_eq!(attempt, 0, "{}", buffer_text(frame.buffer));
        drop(frames);
        requests
            .recv()
            .await
            .expect("image should request a redraw");
    }
    unreachable!()
}

#[tokio::test]
async fn ag_split_chat_reply_uses_the_configured_thumbnail_size() -> color_eyre::Result<()> {
    let dir = tempfile::tempdir()?;
    image::RgbImage::new(120, 60).save(dir.path().join("screen.png"))?;
    let mut app = crate::app::test_support::make_test_app().await;
    let app = app.as_mut();
    app.local_settings.tui.image_preview_size = ImagePreviewSize::Medium;
    let pane = app.thread_views.current_mut();
    pane.transcript_view.image_protocol = Some(ImageProtocol::Kitty);
    pane.transcript_cells = vec![Arc::new(AgentMarkdownCell::new(
        "![Screen](screen.png)".into(),
        dir.path(),
    ))];
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let area = Rect::from(tui.terminal.size()?);
    tui.terminal.set_viewport_area(area);
    let layout = crate::app::side_pane::SidePaneLayout {
        passive: Rect::new(0, 0, area.width / 2, area.height),
        passive_thread: codex_protocol::ThreadId::new(),
        focused: Rect::default(),
        divider: area.width / 2,
        tab_strip: Rect::default(),
    };
    let draw = |pane: &mut crate::app::ThreadView, tui: &mut Tui| {
        let mut frame = tui.terminal.get_frame();
        layout.paint_companion(pane, &mut frame, &app.local_settings, &app.keymap, false);
        frame.image_placements.first().map(|image| image.area)
    };
    assert!(draw(pane, &mut tui).is_none());
    let (frames, mut requests) = FrameRequester::test_channel();
    pane.transcript_view
        .request_visible_images(&frames, async { true });
    drop(frames);
    requests
        .recv()
        .await
        .expect("the companion pane should request a redraw");
    let tile = draw(pane, &mut tui).expect("the companion pane should show the screenshot");
    assert_eq!((tile.width, tile.height), (12, 4));
    assert!(tile.right() <= layout.divider);
    Ok(())
}

#[tokio::test]
async fn ag_question_panel_allows_transcript_image_actions() -> color_eyre::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("screen.png");
    image::RgbImage::new(320, 320).save(&path)?;
    let mut app = crate::app::test_support::make_test_app().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    let size = tui.terminal.size()?;
    app.chat_widget
        .set_pet_image_support_for_tests(PetImageSupport::Supported(ImageProtocol::Kitty));
    app.transcript_cells = vec![Arc::new(crate::history_cell::new_user_prompt(
        "[Image #1]".into(),
        Vec::new(),
        Vec::new(),
        vec![
            format!(
                "data:image/png;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(std::fs::read(path)?)
            )
            .into(),
        ],
    ))];
    let mut frames = crate::tui::test_support::record_frame_requests(&mut tui);
    app.render_owned_transcript(&mut tui, size)?;
    app.transcript_view
        .request_visible_images(&tui.frame_requester(), async { true });
    tokio::time::timeout(Duration::from_secs(5), async {
        while tui.retained_images.is_empty() {
            frames.recv().await.expect("image should request a redraw");
            app.render_owned_transcript(&mut tui, size)?;
        }
        Ok::<(), color_eyre::Report>(())
    })
    .await??;
    app.chat_widget
        .handle_request_user_input_now(crate::bottom_pane::UserInputRequest {
            thread_id: codex_protocol::ThreadId::new(),
            request_id: codex_app_server_protocol::RequestId::Integer(1),
            questions: vec![codex_app_server_protocol::ToolRequestUserInputQuestion {
                id: "choice".into(),
                header: "Question".into(),
                question: "Which option?".into(),
                is_other: false,
                is_secret: false,
                options: Some(vec![
                    codex_app_server_protocol::ToolRequestUserInputOption {
                        label: "First".into(),
                        description: "The first option.".into(),
                    },
                ]),
            }],
            is_blocking: true,
        });
    app.render_owned_transcript(&mut tui, size)?;
    let screen = buffer_text(last_rendered_buffer(&tui.terminal));
    assert!(screen.contains("Which option?"));
    assert!(!screen.contains("Full"));
    let hit = app
        .transcript_view
        .preview_hits()
        .into_iter()
        .find(|hit| hit.action == Action::Toggle)
        .expect("visible preview");
    assert!(
        tui.retained_images
            .iter()
            .any(|image| image.area == hit.hover)
    );
    let escape = TuiEvent::Key(KeyCode::Esc.into());
    let area = hit.hover;
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, area.x, area.y));
    app.render_owned_transcript(&mut tui, size)?;
    let text = buffer_text(last_rendered_buffer(&tui.terminal));
    let lines = text.lines().collect::<Vec<_>>();
    let buttons = usize::from(area.bottom()) + 1;
    assert!(lines[buttons - 1].trim().is_empty());
    assert_eq!(lines[buttons].trim(), "[Open]");
    assert_eq!(lines[buttons + 1].trim(), "[Full]");
    assert!(lines[buttons + 2].trim().is_empty());
    assert_eq!(click(&mut app, &tui, area, Action::External).len(), 1);
    click(&mut app, &tui, area, Action::Fullscreen);
    app.render_owned_transcript(&mut tui, size)?;
    assert!(buffer_text(last_rendered_buffer(&tui.terminal)).contains("Close"));
    assert!(app.preview_input(&tui, &escape, |_, _| unreachable!()));
    app.render_owned_transcript(&mut tui, size)?;
    assert!(buffer_text(last_rendered_buffer(&tui.terminal)).contains("Which option?"));
    click(&mut app, &tui, area, Action::Toggle);
    assert_eq!(app.chat_widget.fork.previews.expanded_images().len(), 1);
    assert!(!app.preview_input(&tui, &escape, |_, _| unreachable!()));
    assert!(!app.preview_input(
        &tui,
        &TuiEvent::Key(KeyCode::Enter.into()),
        |_, _| unreachable!()
    ));
    tui.set_owned_screen(false)?;
    Ok(())
}

#[tokio::test]
async fn ag_chat_images_share_expansion_lightbox_and_desktop_controls() -> color_eyre::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("screen.png");
    image::RgbImage::new(320, 320).save(&path)?;
    let png = base64::engine::general_purpose::STANDARD.encode(std::fs::read(&path)?);
    let file = Attachment::File(path.as_path().into());
    let cases: [(Arc<dyn HistoryCell>, Attachment); 4] = [
        (
            Arc::new(AgentMarkdownCell::new(
                "![Screen](screen.png)".into(),
                dir.path(),
            )),
            file.clone(),
        ),
        (
            Arc::new(image_generation_cell(
                "generated".into(),
                "completed",
                None,
                Some(AbsolutePathBuf::try_from(path.clone())?),
            )),
            file.clone(),
        ),
        (
            Arc::new(new_view_image_tool_call(
                "inspected".into(),
                LegacyAppPathString::from_path(&path),
                Some(&local_image_uri(&path)),
            )),
            file,
        ),
        (
            Arc::new(screenshot_call(&png)),
            Attachment::Data(png.into()),
        ),
    ];
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    let area = Rect::from(tui.terminal.size()?);
    tui.terminal.set_viewport_area(area);
    for (cell, source) in cases {
        let mut app = crate::app::test_support::make_test_app().await;
        let cells = [cell];
        let view = &mut app.transcript_view;
        view.image_protocol = Some(ImageProtocol::Kitty);
        if matches!(source, Attachment::Data(_)) {
            view.sync_turn_details(&cells, true, None);
            view.render(area, &mut Buffer::empty(area), &cells);
            view.handle_key(KeyCode::F(4).into(), &cells);
            view.handle_key(KeyCode::Enter.into(), &cells);
        } else {
            view.set_presentation(true, HistoryRenderMode::Rich);
        }
        let tile = render_image(&mut app, &mut tui, &cells).await;
        assert_eq!(
            click(&mut app, &tui, tile, Action::External),
            [source.clone()]
        );
        assert!(click(&mut app, &tui, tile, Action::Toggle).is_empty());
        let wide = render_image(&mut app, &mut tui, &cells).await;
        assert!(wide.height > tile.height);
        assert!(click(&mut app, &tui, wide, Action::Fullscreen).is_empty());
        let lightbox = render_image(&mut app, &mut tui, &cells).await;
        assert!(lightbox.height > wide.height);
        // Changing the terminal font can resize cells without changing the viewport.
        app.transcript_view.cell_size = Some((10, 20));
        assert_eq!(render_image(&mut app, &mut tui, &cells).await, lightbox);
        app.transcript_view.cell_size = None;
        assert_eq!(
            click(&mut app, &tui, lightbox, Action::External),
            [source.clone()]
        );
        let mut opened = Vec::new();
        let right = TuiEvent::Key(KeyCode::Right.into());
        assert!(app.preview_input(&tui, &right, |_, image| opened.push(image)));
        assert_eq!(opened, [source]);
        for expected in [wide, tile] {
            assert!(
                app.preview_input(&tui, &TuiEvent::Key(KeyCode::Esc.into()), |_, _| panic!(
                    "unexpected desktop request"
                ))
            );
            assert_eq!(render_image(&mut app, &mut tui, &cells).await, expected);
        }
        for (current, expected) in [(tile, wide), (wide, tile)] {
            assert!(click(&mut app, &tui, current, Action::Toggle).is_empty());
            assert_eq!(render_image(&mut app, &mut tui, &cells).await, expected);
        }
    }
    tui.set_owned_screen(false)?;
    Ok(())
}
