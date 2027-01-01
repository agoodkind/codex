//! [ag] Select the workspace write principals before resolving their Windows SIDs.

use crate::workspace_write_root_overlaps_path;
use std::path::Path;
use std::path::PathBuf;

pub(super) fn overlapping_roots<'a>(
    write_roots: &'a [PathBuf],
    path: &'a Path,
) -> impl Iterator<Item = &'a Path> {
    write_roots
        .iter()
        .filter(move |root| workspace_write_root_overlaps_path(root, path))
        .map(PathBuf::as_path)
}

pub(super) fn fallback_roots<'a>(
    command_cwd: &'a Path,
    write_roots: &'a [PathBuf],
) -> impl Iterator<Item = &'a Path> {
    write_roots
        .is_empty()
        .then_some(command_cwd)
        .into_iter()
        .chain(write_roots.iter().map(PathBuf::as_path))
}
