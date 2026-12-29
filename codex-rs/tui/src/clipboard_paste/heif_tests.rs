use super::clipboard_images;
use pretty_assertions::assert_eq;

const PHOTO: &[u8] = include_bytes!("../../assets/attachment-test.heic");

#[test]
fn ag_heif_clipboard_file_takes_precedence_over_bitmap() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("photo.HEIF");
    std::fs::write(&photo, PHOTO)?;
    let images = clipboard_images([photo], || panic!("unexpected clipboard bitmap"))?;
    let sizes: Vec<_> = images
        .map(|image| (image.width(), image.height()))
        .collect();
    assert_eq!(sizes, [(96, 45)]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn ag_heif_drop_copies_the_file_before_release() -> anyhow::Result<()> {
    use crate::image_drop::DropSession;
    use crate::image_drop::Outcome;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    let dir = tempfile::tempdir()?;
    let photo = dir.path().join("photo.heiv");
    std::fs::write(&photo, PHOTO)?;
    let uri = url::Url::from_file_path(&photo).unwrap();
    for (mime, bytes) in [
        ("text/uri-list", uri.as_str().as_bytes()),
        ("image/heic", PHOTO),
    ] {
        let mut drop = DropSession::default();
        let mut out = Vec::new();
        let offer = format!("t=M:x=2:y=2:o=1;{mime}");
        assert!(matches!(
            drop.handle(offer.as_bytes(), true, &mut out)?,
            Outcome::Started
        ));
        for part in STANDARD.encode(bytes).as_bytes().chunks(4096) {
            let data = format!("t=r:x=1;{}", std::str::from_utf8(part)?);
            drop.handle(data.as_bytes(), false, &mut out)?;
        }
        let Outcome::Images(files) = drop.handle(b"t=r:x=1", false, &mut out)? else {
            panic!("expected a HEIF copy");
        };
        drop.finish(true, &mut out)?;
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(&files[0])?, PHOTO);
        assert!(crate::image_decode::heif::has_extension(&files[0]));
    }
    Ok(())
}
