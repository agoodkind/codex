use super::*;
use crate::app::owned_transcript::tests::buffer_text;
use crate::app::owned_transcript::tests::mouse;
use crate::chatwidget::ClipboardPasteContext;
use crate::custom_terminal::test_support::last_rendered_buffer;
use crate::pets::PetImageSupport;
use crate::transcript_image::attachments::Layout;
use codex_config::types::ImagePreviewSize;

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
    image::RgbaImage::from_pixel(80, 120, image::Rgba([32, 128, 192, 255])).save(&image)?;
    app.chat_widget.attach_images(
        [dir.path().join("missing.png"), image],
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
    assert_eq!(tile.height, 9);
    let cursor = tui.terminal.last_known_cursor_pos;
    let click = |app: &mut App, tui: &Tui, rect: Rect| {
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
        ] {
            assert!(
                app.preview_input(tui, &mouse(kind, rect.x, rect.y), |_, _| panic!(
                    "unexpected desktop request"
                ))
            );
        }
    };
    click(&mut app, &tui, tile);
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert!(tui.retained_images[0].area.height > tile.height);
    let controls = app
        .chat_widget
        .composer_images
        .as_ref()
        .unwrap()
        .draft
        .hits
        .borrow()
        .clone();
    let button = controls
        .iter()
        .find(|hit| hit.action == Action::Fullscreen)
        .unwrap();
    click(&mut app, &tui, button.area);
    app.render_owned_transcript(&mut tui, size)?;
    while tui.retained_images.is_empty() {
        frames.recv().await.unwrap();
        app.render_owned_transcript(&mut tui, size)?;
    }
    assert_eq!(tui.retained_images[0].area.height, size.height - 1);
    let esc = TuiEvent::Key(KeyCode::Esc.into());
    for _ in 0..2 {
        assert!(app.preview_input(&tui, &esc, |_, _| panic!("unexpected desktop request")));
    }
    app.render_owned_transcript(&mut tui, size)?;
    assert_eq!(tui.terminal.last_known_cursor_pos, cursor);
    assert_eq!(buffer_text(last_rendered_buffer(&tui.terminal)), text);
    tui.set_owned_screen(false)?;
    Ok(())
}
