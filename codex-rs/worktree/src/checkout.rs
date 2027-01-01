//! [ag] Check repository membership and managed checkout identity before changing a worktree.

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use std::fs;
use std::path::Component;
use std::path::Path;
use std::path::PathBuf;

use crate::git::git_path;
use crate::git::git_path_from_bytes;

pub(super) fn registered_checkout(
    managed_root: &Path,
    source_common_dir: &Path,
    root: &Path,
) -> Option<PathBuf> {
    let bucket = root.parent()?;
    // Keep aliases from changing which registration supplies the metadata.
    if ![root, bucket]
        .into_iter()
        .all(|path| fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_dir()))
    {
        return None;
    }
    let canonical_root = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let linked_git_file = fs::symlink_metadata(canonical_root.join(".git"))
        .is_ok_and(|metadata| metadata.file_type().is_file());
    if !has_managed_layout(managed_root, &canonical_root) || !linked_git_file {
        return None;
    }
    if linked_worktree_common_dir(&canonical_root).ok().as_deref() != Some(source_common_dir) {
        return None;
    }
    // A different linked checkout can occupy a stale registration's path.
    // Require its administration directory to point back to this checkout.
    let Ok(git_dir) = resolve_git_path(&canonical_root, "--git-dir") else {
        return None;
    };
    let Ok(backlink) = fs::read(git_dir.join("gitdir")) else {
        return None;
    };
    let backlink = backlink.strip_suffix(b"\n").unwrap_or(&backlink);
    #[cfg(windows)]
    let backlink = backlink.strip_suffix(b"\r").unwrap_or(backlink);
    let Ok(backlink) = git_path_from_bytes(backlink) else {
        return None;
    };
    let Ok(backlink) = dunce::canonicalize(git_dir.join(backlink)) else {
        return None;
    };
    let Ok(git_file) = dunce::canonicalize(canonical_root.join(".git")) else {
        return None;
    };
    if backlink != git_file {
        return None;
    }
    Some(canonical_root)
}

pub(super) fn is_safe_worktree_cwd(root: &Path, cwd: &Path) -> bool {
    let Ok(root) = dunce::canonicalize(root) else {
        return false;
    };
    dunce::canonicalize(cwd).is_ok_and(|resolved| resolved.is_dir() && resolved.starts_with(&root))
}

pub(super) fn linked_worktree_common_dir(checkout: &Path) -> Result<PathBuf> {
    if checkout != repository_root(checkout)? {
        bail!("{} is not a worktree root", checkout.display());
    }
    let git_dir = resolve_git_path(checkout, "--git-dir")?;
    let common_dir = resolve_git_path(checkout, "--git-common-dir")?;
    if git_dir == common_dir {
        bail!("{} is not a linked worktree", checkout.display());
    }
    Ok(common_dir)
}

pub(super) fn has_managed_layout(root: &Path, checkout: &Path) -> bool {
    let Ok(relative) = checkout.strip_prefix(root) else {
        return false;
    };
    let mut components = relative.components();
    let Some(Component::Normal(bucket)) = components.next() else {
        return false;
    };
    let Some(bucket) = bucket.to_str() else {
        return false;
    };
    bucket.len() == 4
        && bucket.bytes().all(|byte| byte.is_ascii_hexdigit())
        && matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
}

pub(super) fn resolve_git_path(checkout: &Path, argument: &str) -> Result<PathBuf> {
    let path = checkout.join(git_path(checkout, ["rev-parse", argument])?);
    dunce::canonicalize(&path)
        .with_context(|| format!("cannot resolve Git path {}", path.display()))
}

pub(super) fn repository_root(cwd: &Path) -> Result<PathBuf> {
    let path = git_path(cwd, ["rev-parse", "--show-toplevel"])?;
    dunce::canonicalize(&path)
        .with_context(|| format!("cannot resolve repository root {}", path.display()))
}
