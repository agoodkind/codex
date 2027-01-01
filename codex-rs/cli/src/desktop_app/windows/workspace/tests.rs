use super::codex_new_thread_url;
use super::display_workspace_path;
use pretty_assertions::assert_eq;
use std::path::Path;

#[test]
fn display_workspace_path_removes_windows_extended_prefix() {
    assert_eq!(
        display_workspace_path(Path::new(r"\\?\C:\Users\fcoury\code\codex")),
        r"C:\Users\fcoury\code\codex"
    );
}

#[test]
fn display_workspace_path_preserves_unc_prefix() {
    assert_eq!(
        display_workspace_path(Path::new(r"\\?\UNC\server\share\codex")),
        r"\\server\share\codex"
    );
}

#[test]
fn display_workspace_path_leaves_regular_paths_unchanged() {
    assert_eq!(
        display_workspace_path(Path::new(r"C:\Users\fcoury\code\codex")),
        r"C:\Users\fcoury\code\codex"
    );
}

#[test]
fn codex_new_thread_url_encodes_windows_workspace_path() {
    assert_eq!(
        codex_new_thread_url(r"C:\Users\akuma\repos\koba"),
        r"codex://threads/new?path=C%3A%5CUsers%5Cakuma%5Crepos%5Ckoba"
    );
}

#[test]
fn codex_new_thread_url_preserves_verbatim_workspace_path() {
    assert_eq!(
        codex_new_thread_url(r"\\?\C:\Users\akuma\repos\koba"),
        r"codex://threads/new?path=%5C%5C%3F%5CC%3A%5CUsers%5Cakuma%5Crepos%5Ckoba"
    );
}
