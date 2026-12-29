use super::*;

#[tokio::test]
async fn ag_external_image_uses_private_file_with_detected_extension() {
    let images = PastedImages::default();
    let source = Attachment::Data("data:image/unknown;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==".into());
    let path = viewer_path(source, &images).unwrap();
    assert_eq!(path.extension().unwrap(), "png");
    assert_eq!(image::image_dimensions(&path).unwrap(), (1, 1));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
    }
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        use crate::sidebar_file::Action;
        use crate::sidebar_file::LocalFile;
        use codex_utils_path_uri::PathUri;
        let uri = PathUri::from_host_native_path(&path).unwrap();
        assert!(
            LocalFile::inspect_transcript(&uri, Action::OpenDefault)
                .await
                .is_some()
        );
    }
    images.clear();
    assert!(!path.exists());
}

#[test]
fn ag_external_image_rejects_disguised_files_and_links() {
    let images = PastedImages::default();
    for source in [
        Attachment::File(Path::new("report.doc").into()),
        Attachment::Data("https://example.com/photo.png".into()),
        Attachment::Data("data:image/png;base64,dGV4dA==".into()),
    ] {
        assert!(viewer_path(source, &images).is_err());
    }
}
