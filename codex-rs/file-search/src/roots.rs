use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

pub(super) fn get_file_path<'a>(
    path: &'a Path,
    search_directories: &[PathBuf],
) -> Option<(usize, &'a str)> {
    let mut best_match: Option<(usize, &Path)> = None;
    for (idx, root) in search_directories.iter().enumerate() {
        if let Ok(rel_path) = path.strip_prefix(root) {
            let root_depth = root.components().count();
            match best_match {
                Some((best_idx, _))
                    if search_directories[best_idx].components().count() >= root_depth => {}
                _ => {
                    best_match = Some((idx, rel_path));
                }
            }
        }
    }

    let (root_idx, rel_path) = best_match?;
    rel_path.to_str().map(|p| (root_idx, p))
}

pub(super) fn nested<'a>(
    roots: &'a [PathBuf],
    walk_roots: &'a HashSet<&'a Path>,
) -> impl Iterator<Item = bool> + 'a {
    roots.iter().map(|root| {
        root.ancestors()
            .skip(1)
            .any(|parent| walk_roots.contains(parent))
    })
}
