use super::*;
use crate::app::owned_transcript::tests::buffer_text;
use crate::app::owned_transcript::tests::mouse;
use crate::chatwidget::ClipboardPasteContext;
use crate::custom_terminal::test_support::last_rendered_buffer;
use crate::pets::PetImageSupport;
use crate::transcript_image::attachments::Layout;
use codex_config::types::ImagePreviewSize;
use crossterm::event::KeyCode;
use crossterm::event::KeyEventKind;
use ratatui::layout::Position;

#[path = "chat_tests.rs"]
mod chat_tests;

fn corner_is_blue(images: &[ImagePlacement], hit: &Hit) -> bool {
    let icon = images
        .iter()
        .find(|image| image.area == hit.area)
        .expect("corner image");
    let pixels = &icon.image.pixels;
    assert_eq!(pixels[(0, 0)].0[3], 0);
    assert_eq!(pixels.width(), 2 * icon.image.cell_width);
    assert_eq!(pixels.height(), icon.image.cell_height);
    assert!(pixels.pixels().any(|pixel| pixel != &pixels[(0, 0)]));
    pixels.pixels().any(|pixel| pixel.0 == [62, 181, 255, 255])
}

fn center(area: Rect) -> Position {
    Position::new(area.x + area.width / 2, area.y + area.height / 2)
}

fn click_at(app: &mut App, tui: &Tui, point: Position) -> Vec<Attachment> {
    let mut opened = Vec::new();
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        assert!(
            app.preview_input(tui, &mouse(kind, point.x, point.y), |_, source| {
                opened.push(source)
            })
        );
    }
    opened
}

fn click(app: &mut App, tui: &Tui, area: Rect, action: Action) -> Vec<Attachment> {
    let target = if let Some(view) = &app.chat_widget.fork.previews.state.fullscreen {
        let layout = view.lightbox.expect("visible lightbox");
        assert_eq!(layout.image, area);
        let (button, _, _) = layout
            .buttons()
            .find(|(_, _, button)| *button == action)
            .expect("lightbox button");
        return click_at(app, tui, center(button));
    } else {
        let hits = if action == Action::Toggle {
            app.preview_targets()
        } else {
            app.chat_widget.fork.previews.controls.clone()
        };
        let mut matches = hits
            .iter()
            .filter(|hit| hit.hover == area && hit.action == action);
        let hit = matches.next().expect("image action");
        assert!(matches.next().is_none(), "duplicate {action:?} control");
        hit.area
    };
    assert_eq!(area.intersection(target), target);
    click_at(app, tui, center(target))
}

#[tokio::test]
async fn ag_inline_controls_scroll_with_their_image_rows() -> color_eyre::Result<()> {
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.terminal.set_viewport_area(Rect::new(0, 0, 40, 8));
    let mut frame = tui.terminal.get_frame();
    let image = Arc::new(crate::transcript_image::TranscriptImage {
        protocol: ImageProtocol::Kitty,
        survives_history_insertion: true,
        columns: 36,
        rows: 6,
        pixels: image::RgbaImage::new(288, 96),
        cell_width: 8,
        cell_height: 16,
    });
    let mut overlay = Overlay::default();
    for first_row in [0, 2] {
        frame.buffer.reset();
        frame.image_placements.clear();
        frame.image_placements.push(ImagePlacement {
            image: Arc::clone(&image),
            area: Rect::new(2, 1, 36, 4),
            first_row,
            file: None,
            terminal_id: None,
        });
        overlay.show(&mut frame, 0, Corners::Draft, None);
        let text = buffer_text(frame.buffer);
        assert_eq!(
            frame
                .image_placements
                .iter()
                .any(|p| p.area == Rect::new(36, 1, 2, 1)),
            first_row == 0
        );
        assert!(!text.contains("Open externally"));
        assert_eq!(text.contains("Widen"), first_row == 2);
        assert_eq!(text.contains("Full screen"), first_row == 2);
        let middle = frame
            .image_placements
            .iter()
            .find(|p| Arc::ptr_eq(&p.image, &image))
            .unwrap();
        assert_eq!(middle.first_row, first_row.max(1));
        assert_eq!(middle.area.height, 3);
    }
    Ok(())
}

#[test]
fn ag_attachment_preview_presets_fit_the_available_space() {
    for (setting, rows) in [("small", 3), ("medium", 6), ("large", 9)] {
        let config: codex_config::types::Tui =
            toml::from_str(&format!("image_preview_size = '{setting}'")).unwrap();
        let layout = Layout::new(80, 12, 3, config.image_preview_size.rows(), None);
        assert_eq!(
            (layout.visible, layout.rows, layout.columns),
            (3, rows, rows * 2)
        );
    }
    assert_eq!(ImagePreviewSize::default().rows(), 3);
    assert!(toml::from_str::<codex_config::types::Tui>("image_preview_size = 'wide'").is_err());
    assert_eq!(Layout::new(38, 12, 3, 9, None).rows, 6);
    assert_eq!(Layout::new(80, 5, 3, 9, None).rows, 3);
    let narrow = Layout::new(20, 12, 4, 9, None);
    assert_eq!((narrow.visible, narrow.hidden), (2, 2));
}

#[tokio::test]
async fn ag_attachment_preview_click_resize_and_escape_preserve_the_draft() -> color_eyre::Result<()>
{
    let mut app = crate::app::test_support::make_test_app().await;
    let size = ratatui::layout::Size::new(80, 32);
    let mut tui = crate::tui::test_support::make_test_tui_with_size(size)?;
    tui.set_owned_screen(true)?;
    app.chat_widget
        .set_pet_image_support_for_tests(PetImageSupport::Supported(ImageProtocol::Kitty));
    app.chat_widget.local_settings.tui.image_preview_size = ImagePreviewSize::Large;
    let dir = tempfile::tempdir()?;
    let image = dir.path().join("sample.png");
    // Only the lightbox has enough pixels to preserve every alternating column.
    image::RgbaImage::from_fn(230, 345, |x, _| {
        image::Rgba([if x % 2 == 0 { 0 } else { 255 }, 128, 192, 255])
    })
    .save(&image)?;
    app.chat_widget.attach_images(
        [dir.path().join("missing.png"), image.clone()],
        ClipboardPasteContext::Composer,
    );
    let mut frames = crate::tui::test_support::record_frame_requests(&mut tui);
    app.render_owned_transcript(&mut tui, size)?;
    let text = buffer_text(last_rendered_buffer(&tui.terminal));
    assert!(text.matches("[Image").count() >= 2);
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    let mixed = buffer_text(last_rendered_buffer(&tui.terminal));
    assert_eq!(mixed.matches("[Image #1]").count(), 2);
    assert_eq!(mixed.matches("[Image #2]").count(), 1);
    let tile = draft_tile(&app).expect("draft preview");
    assert_eq!((tile.width, tile.height), (13, 9));
    let point = center(tile);
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, point.x, point.y));
    app.render_owned_transcript(&mut tui, size)?;
    let toolbar = app.chat_widget.fork.previews.controls.clone();
    assert_eq!(toolbar.len(), 3);
    for hit in &toolbar {
        assert_eq!(hit.area.intersection(tile), hit.area);
        assert_eq!(app.hovered_preview(Some(center(hit.area))), Some(tile));
    }
    let highlighted = |images: &[ImagePlacement]| {
        toolbar
            .iter()
            .filter(|hit| corner_is_blue(images, hit))
            .map(|hit| hit.action)
            .collect::<Vec<_>>()
    };
    assert!(highlighted(&tui.retained_images).is_empty());
    for hit in &toolbar {
        let point = center(hit.area);
        app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, point.x, point.y));
        app.render_owned_transcript(&mut tui, size)?;
        assert_eq!(highlighted(&tui.retained_images), [hit.action]);
    }
    let gap = Position::new(tile.x, tile.bottom());
    assert_eq!(app.hovered_preview(Some(gap)), None);
    assert!(app.attachment_hit(gap.x, gap.y).is_none());
    let button = center(toolbar[0].area);
    for (kind, point) in [
        (MouseEventKind::Down(MouseButton::Left), button),
        (MouseEventKind::Drag(MouseButton::Left), gap),
        (MouseEventKind::Up(MouseButton::Left), gap),
    ] {
        let event = mouse(kind, point.x, point.y);
        app.observe_pointer(&mut tui, &event);
        app.preview_input(&tui, &event, |_, _| panic!("release outside the button"));
        app.render_owned_transcript(&mut tui, size)?;
        if matches!(kind, MouseEventKind::Up(_)) {
            assert!(app.chat_widget.fork.previews.controls.is_empty());
            assert!(tui.retained_images.iter().any(|image| image.area == tile));
        } else {
            assert_eq!(highlighted(&tui.retained_images), [Action::Remove]);
        }
    }
    hover_draft(&mut app, &mut tui, tile)?;
    for pos in tile.positions() {
        let covered = tui
            .retained_images
            .iter()
            .filter(|p| p.area.contains(pos))
            .count();
        assert_eq!(covered, 1);
    }
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, 0, 0));
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(draft_tile(&app), Some(tile));
    assert_eq!(buffer_text(last_rendered_buffer(&tui.terminal)), mixed);
    assert!(app.chat_widget.fork.previews.controls.is_empty());
    hover_draft(&mut app, &mut tui, tile)?;
    let cursor = tui.terminal.last_known_cursor_pos;
    let external = |app: &mut App, tui: &Tui, area: Rect| {
        assert_eq!(
            click(app, tui, area, Action::External),
            [Attachment::File(image.as_path().into())]
        );
    };
    assert!(click(&mut app, &tui, tile, Action::Fullscreen).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.len() < 4 {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    let modal = tui.retained_images[0].area;
    assert!(modal.height > tile.height);
    let original = Arc::clone(&tui.retained_images[0].image);
    assert_eq!(modal, Rect::new(0, 1, size.width, size.height - 2));
    let controls = buffer_text(last_rendered_buffer(&tui.terminal));
    assert!(controls.contains("Close (Esc)"));
    assert!(controls.contains("Open externally (O)"));
    assert!(controls.contains("Remove (Del)"));
    let close = &tui.retained_images[1];
    let x = close.area.x;
    let y = close.area.y;
    let icon = Arc::clone(&close.image);
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, x, y));
    app.render_owned_transcript(&mut tui, size)?;
    assert!(Arc::ptr_eq(&icon, &tui.retained_images[1].image));
    assert_eq!(controls, buffer_text(last_rendered_buffer(&tui.terminal)));
    let (width, height) = original.pixels.dimensions();
    let x = (width - 230) / 2;
    assert_eq!(original.pixels[(x, height / 2)].0, [0, 128, 192, 255]);
    assert_eq!(original.pixels[(x + 1, height / 2)].0, [255, 128, 192, 255]);
    assert_eq!(
        original.pixels[(original.pixels.width() / 2, 0)].0,
        [0, 0, 0, 255]
    );
    app.observe_pointer(&mut tui, &TuiEvent::FocusLost);
    app.render_owned_transcript(&mut tui, size)?;
    assert!(Arc::ptr_eq(&original, &tui.retained_images[0].image));
    external(&mut app, &tui, modal);
    let mut opened = Vec::new();
    let right = crossterm::event::KeyEvent::from(KeyCode::Right);
    for kind in [
        KeyEventKind::Press,
        KeyEventKind::Repeat,
        KeyEventKind::Release,
    ] {
        let event = TuiEvent::Key(crossterm::event::KeyEvent { kind, ..right });
        assert!(app.preview_input(&tui, &event, |_, source| opened.push(source)));
    }
    assert_eq!(opened, [Attachment::File(image.as_path().into())]);
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.retained_images[0].area, modal);
    assert!(click(&mut app, &tui, modal, Action::Toggle).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(draft_tile(&app), Some(tile));
    assert!(click(&mut app, &tui, tile, Action::Toggle).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    let wide = draft_tile(&app).expect("expanded draft preview");
    assert!(wide.height > tile.height);
    hover_draft(&mut app, &mut tui, wide)?;
    assert!(click(&mut app, &tui, wide, Action::Fullscreen).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.len() < 4 {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert_eq!(tui.retained_images[0].area, modal);
    for key in [KeyCode::Left, KeyCode::Esc] {
        assert!(
            app.preview_input(&tui, &TuiEvent::Key(key.into()), |_, _| panic!(
                "unexpected desktop request"
            ))
        );
    }
    for key in [KeyCode::Left, KeyCode::Right] {
        assert!(
            !app.preview_input(&tui, &TuiEvent::Key(key.into()), |_, _| panic!(
                "unexpected desktop request"
            ))
        );
    }
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, 0, 0));
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.terminal.last_known_cursor_pos, cursor);
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert_eq!(buffer_text(last_rendered_buffer(&tui.terminal)), mixed);
    hover_draft(&mut app, &mut tui, tile)?;
    assert!(click(&mut app, &tui, tile, Action::Fullscreen).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.len() < 4 {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert!(click(&mut app, &tui, modal, Action::Remove).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    assert!(draft_tile(&app).is_none());
    assert_eq!(app.chat_widget.composer_text_with_pending(), "[Image #1]");
    assert!(image.is_file());
    tui.set_owned_screen(false)?;
    Ok(())
}

fn hover_draft(app: &mut App, tui: &mut Tui, area: Rect) -> color_eyre::Result<()> {
    let point = center(area);
    app.observe_pointer(tui, &mouse(MouseEventKind::Moved, point.x, point.y));
    let size = tui.terminal.size()?;
    app.render_owned_transcript(tui, size)?;
    Ok(())
}

fn draft_tile(app: &App) -> Option<Rect> {
    app.chat_widget
        .composer_images
        .as_ref()?
        .draft
        .hits
        .borrow()
        .iter()
        .find(|hit| hit.action == Action::Toggle)
        .map(|hit| hit.hover)
}

#[tokio::test]
async fn ag_keyboard_operates_on_the_highlighted_draft_image() -> color_eyre::Result<()> {
    let dir = tempfile::tempdir()?;
    let first = dir.path().join("first.png");
    let second = dir.path().join("second.png");
    for path in [&first, &second] {
        image::RgbImage::new(320, 320).save(path)?;
    }
    let mut app = crate::app::test_support::make_test_app().await;
    let size = ratatui::layout::Size::new(44, 48);
    let mut tui = crate::tui::test_support::make_test_tui_with_size(size)?;
    tui.set_owned_screen(true)?;
    app.chat_widget
        .set_pet_image_support_for_tests(PetImageSupport::Supported(ImageProtocol::Kitty));
    app.chat_widget
        .attach_images([first.clone(), second], ClipboardPasteContext::Composer);
    let mut frames = crate::tui::test_support::record_frame_requests(&mut tui);
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.len() < 2 {
        frames
            .recv()
            .await
            .expect("draft image should request a redraw");
        app.render_owned_transcript(&mut tui, size)?;
    }
    let mut opened = Vec::new();
    let mut press = |app: &mut App, tui: &Tui, key| {
        app.preview_input(
            tui,
            &TuiEvent::Key(crossterm::event::KeyEvent::from(key)),
            |_, source| opened.push(source),
        )
    };
    use Action::Fullscreen;
    use Action::Remove;
    use Action::Widen;
    use KeyCode::Down;
    use KeyCode::Left;
    use KeyCode::Right;
    use KeyCode::Up;
    for (key, index, expected) in [
        (Up, 0, Remove),
        (Down, 0, Fullscreen),
        (Up, 0, Remove),
        (Right, 1, Remove),
        (Left, 0, Remove),
        (Down, 0, Fullscreen),
        (Right, 1, Remove),
        (Down, 1, Fullscreen),
        (Left, 1, Widen),
        (Left, 0, Fullscreen),
        (Left, 0, Widen),
    ] {
        assert!(press(&mut app, &tui, key));
        app.render_owned_transcript(&mut tui, size)?;
        let buffer = last_rendered_buffer(&tui.terminal);
        let controls = &app.chat_widget.fork.previews.controls;
        let tiles = app
            .chat_widget
            .composer_images
            .as_ref()
            .unwrap()
            .draft
            .tiles
            .borrow();
        assert_eq!(controls.len(), 3);
        for hit in controls {
            assert!(hit.same_image(&tiles[index]));
            let button = &buffer[center(hit.area)];
            assert!(!button.modifier.contains(ratatui::style::Modifier::REVERSED));
            assert_eq!(button.bg, buffer[(hit.hover.x, hit.hover.y)].bg);
            assert_eq!(
                corner_is_blue(&tui.retained_images, hit),
                hit.action == expected
            );
        }
    }
    let hints = buffer_text(last_rendered_buffer(&tui.terminal));
    assert!(hints.contains("Arrow keys Navigate"));
    assert!(hints.contains("Enter Select"));
    assert!(hints.contains("Esc Back"));
    assert!(press(&mut app, &tui, KeyCode::Enter));
    app.render_owned_transcript(&mut tui, size)?;
    assert!(press(&mut app, &tui, Right));
    assert!(press(&mut app, &tui, KeyCode::Enter));
    assert!(press(&mut app, &tui, KeyCode::Char('o')));
    assert!(app.chat_widget.fork.previews.state.fullscreen.is_some());
    assert!(press(&mut app, &tui, KeyCode::Esc));
    assert!(app.chat_widget.fork.previews.state.fullscreen.is_none());
    assert_eq!(
        app.chat_widget
            .fork
            .previews
            .state
            .expanded_drafts()
            .count(),
        1
    );
    assert!(press(&mut app, &tui, KeyCode::Esc));
    assert_eq!(
        app.chat_widget
            .fork
            .previews
            .state
            .expanded_drafts()
            .count(),
        0
    );
    assert!(press(&mut app, &tui, Up));
    assert!(press(&mut app, &tui, KeyCode::Enter));
    assert_eq!(opened, [Attachment::File(first.as_path().into())]);
    assert_eq!(app.chat_widget.draft_images().len(), 1);
    assert_eq!(app.chat_widget.composer_text_with_pending(), "[Image #1]");
    tui.set_owned_screen(false)?;
    Ok(())
}
