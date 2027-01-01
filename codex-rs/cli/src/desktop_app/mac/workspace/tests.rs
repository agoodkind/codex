use super::codex_new_thread_url;
use super::parse_hdiutil_attach_mount_point;
use pretty_assertions::assert_eq;
use std::path::Path;

#[test]
fn parses_mount_point_from_tab_separated_hdiutil_output() {
    let output = "/dev/disk2s1\tApple_HFS\tCodex\t/Volumes/Codex\n";
    assert_eq!(
        parse_hdiutil_attach_mount_point(output).as_deref(),
        Some("/Volumes/Codex")
    );
}

#[test]
fn parses_mount_point_with_spaces() {
    let output = "/dev/disk2s1\tApple_HFS\tCodex Installer\t/Volumes/Codex Installer\n";
    assert_eq!(
        parse_hdiutil_attach_mount_point(output).as_deref(),
        Some("/Volumes/Codex Installer")
    );
}

#[test]
fn codex_new_thread_url_encodes_workspace_path() {
    let url = url::Url::parse(&codex_new_thread_url(Path::new("/tmp/codex workspace/#1")))
        .expect("deep link should parse");

    assert_eq!(
        (
            url.scheme().to_string(),
            url.host_str().map(str::to_string),
            url.path().to_string(),
            url.query_pairs().into_owned().collect::<Vec<_>>(),
        ),
        (
            "codex".to_string(),
            Some("threads".to_string()),
            "/new".to_string(),
            vec![("path".to_string(), "/tmp/codex workspace/#1".to_string())],
        )
    );
}
