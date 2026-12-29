use super::*;
use base64::Engine;
use codex_app_server_protocol::ImageReference;
use pretty_assertions::assert_eq;

// The original test artwork contains a sunset with red and blue peaks.
const PHOTO: &[u8] = include_bytes!("../../../assets/attachment-test.heic");

#[tokio::test]
async fn ag_heif_paste_preserves_the_source_and_sends_png() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let preview = crate::image_decode::preview_bytes(PHOTO)?;
    assert_eq!(preview.size, (96, 45));
    for snapshot in [false, true] {
        let (mut chat, mut events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
        chat.thread_id = Some(ThreadId::new());
        chat.snapshot_local_images = snapshot;
        for suffix in ["HEIC", "heiv", "HeIf"] {
            let path = dir.path().join(format!("photo.{suffix}"));
            std::fs::write(&path, PHOTO)?;
            chat.handle_paste(path.display().to_string());
            std::fs::remove_file(path)?;
        }
        let paths = chat.bottom_pane.composer_local_image_paths();
        assert_eq!(paths.len(), 3);
        for path in paths {
            assert_eq!(std::fs::read(path)?, PHOTO);
        }
        chat.handle_key_event(KeyCode::Enter.into());
        assert!(chat.pending_image_submission.is_some());
        while let Some(event) = events.recv().await {
            if let AppEvent::ImagesPrepared(id) = event {
                chat.on_images_prepared(id);
                break;
            }
        }
        let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
            panic!("expected image submission");
        };
        let mut count = 0;
        for item in items {
            if let UserInput::Image {
                image: ImageReference::Inline { url },
                ..
            } = item
            {
                let payload = url.strip_prefix("data:image/png;base64,").unwrap();
                let png = base64::engine::general_purpose::STANDARD.decode(payload)?;
                assert_eq!(image::load_from_memory(&png)?, preview.image);
                count += 1;
            }
        }
        assert_eq!(count, 3);
    }
    Ok(())
}

#[test]
fn ag_heif_rejects_invalid_content() {
    for bytes in [b"invalid".as_slice(), &PHOTO[..32]] {
        assert!(crate::image_decode::preview_bytes(bytes).is_err());
    }
}
