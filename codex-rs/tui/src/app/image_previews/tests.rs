use super::*;
use crate::app::owned_transcript::tests::buffer_text;
use crate::app::owned_transcript::tests::mouse;
use crate::chatwidget::ClipboardPasteContext;
use crate::custom_terminal::test_support::last_rendered_buffer;
use crate::pets::PetImageSupport;
use crate::transcript_image::attachments::Layout;
use codex_config::types::ImagePreviewSize;

#[path = "chat_tests.rs"]
mod chat_tests;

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
    let target = if let Some(view) = &app.chat_widget.fork.previews.fullscreen {
        assert_eq!(view.image_area, Some(area));
        view.corners()
            .buttons(area)
            .find(|(_, button)| *button == action)
            .expect("lightbox button")
            .0
    } else {
        let mut hits = app.transcript_view.preview_hits();
        if let Some(images) = &app.chat_widget.composer_images {
            hits.extend(images.draft.hits.borrow().iter().cloned());
        }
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
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    let size = tui.terminal.size()?;
    app.chat_widget
        .set_pet_image_support_for_tests(PetImageSupport::Supported(ImageProtocol::Kitty));
    app.chat_widget.local_settings.tui.image_preview_size = ImagePreviewSize::Large;
    let dir = tempfile::tempdir()?;
    let image = dir.path().join("sample.png");
    // Only the lightbox has enough pixels to preserve every alternating column.
    image::RgbaImage::from_fn(240, 360, |x, _| {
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
    assert_eq!(text.matches("[Image").count(), 2);
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    let mixed = buffer_text(last_rendered_buffer(&tui.terminal));
    assert_eq!(mixed.matches("[Image #1]").count(), 2);
    assert_eq!(mixed.matches("[Image #2]").count(), 1);
    let tile = tui.retained_images[0].area;
    assert_eq!((tile.width, tile.height), (13, 9));
    let original = Arc::clone(&tui.retained_images[0].image);
    let point = center(tile);
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, point.x, point.y));
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.retained_images[0].area, tile);
    assert!(tui.retained_images[0].image.pixels != original.pixels);
    assert_eq!(buffer_text(last_rendered_buffer(&tui.terminal)), mixed);
    app.observe_pointer(&mut tui, &mouse(MouseEventKind::Moved, 0, 0));
    app.render_owned_transcript(&mut tui, size)?;
    assert!(tui.retained_images[0].image.pixels == original.pixels);
    assert_eq!(buffer_text(last_rendered_buffer(&tui.terminal)), mixed);
    let cursor = tui.terminal.last_known_cursor_pos;
    let external = |app: &mut App, tui: &Tui, area: Rect| {
        assert_eq!(
            click(app, tui, area, Action::External),
            [Attachment::File(image.as_path().into())]
        );
    };
    external(&mut app, &tui, tile);
    assert!(click(&mut app, &tui, tile, Action::Fullscreen).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    let modal = tui.retained_images[0].area;
    assert!(modal.height > tile.height);
    let original = Arc::clone(&tui.retained_images[0].image);
    assert_eq!(modal, Rect::from(size));
    let (width, height) = original.pixels.dimensions();
    let x = (width - 240) / 2;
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
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.retained_images[0].area, modal);
    assert!(click(&mut app, &tui, modal, Action::Toggle).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.retained_images[0].area, tile);
    assert!(click(&mut app, &tui, tile, Action::Toggle).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert!(tui.retained_images[0].area.height > tile.height);
    let wide = tui.retained_images[0].area;
    external(&mut app, &tui, wide);
    assert!(click(&mut app, &tui, wide, Action::Fullscreen).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert_eq!(tui.retained_images[0].area, modal);
    let esc = TuiEvent::Key(KeyCode::Esc.into());
    for _ in 0..2 {
        assert!(app.preview_input(&tui, &esc, |_, _| panic!("unexpected desktop request")));
    }
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.terminal.last_known_cursor_pos, cursor);
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert_eq!(buffer_text(last_rendered_buffer(&tui.terminal)), mixed);
    assert!(click(&mut app, &tui, tile, Action::Fullscreen).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert!(click(&mut app, &tui, modal, Action::Remove).is_empty());
    app.render_owned_transcript(&mut tui, size)?;
    assert!(tui.retained_images.is_empty());
    assert_eq!(app.chat_widget.composer_text_with_pending(), "[Image #1]");
    assert!(image.is_file());
    tui.set_owned_screen(false)?;
    Ok(())
}
