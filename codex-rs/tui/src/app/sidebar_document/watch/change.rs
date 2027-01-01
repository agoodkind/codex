use super::Status;
use codex_utils_path_uri::PathUri;

pub(super) fn requires_refresh(
    status: &Status,
    root_request: uuid::Uuid,
    request: uuid::Uuid,
    path: &PathUri,
    changed: &[codex_utils_absolute_path::AbsolutePathBuf],
) -> bool {
    let watched = match status {
        Status::SymlinkTarget(id, target) if request == *id => target,
        _ if request == root_request => path,
        _ => return false,
    };
    changed
        .iter()
        .any(|p| watched.starts_with(&PathUri::from_abs_path(p)))
}
