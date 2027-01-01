//! [ag] Select read-only mount targets using descriptor-relative observations.

use super::*;

pub(super) fn check_mask_ancestors(missing: &HashSet<PathBuf>, masks: &[Mount]) -> Result<()> {
    if missing.is_empty() {
        return Ok(());
    }
    // A missing parent needs a mask at or above it. A deeper mask means
    // the directory reappeared after we skipped its bind and is movable.
    for mask in masks {
        if matches!(mask.op, Op::FileMask | Op::EmptyFile | Op::Tmpfs(_))
            && let Some(dir) = mask.dest.ancestors().skip(1).find(|p| missing.contains(*p))
        {
            return Err(CodexErr::Fatal(format!("mount ancestor changed: {dir:?}")));
        }
    }
    Ok(())
}

/// Use the chosen mount source for both the mask and the directories that keep
/// it in place. A logical root such as TMPDIR may have been retargeted by now.
pub(super) fn plan_read_only_mount(
    root: &WritableRoot,
    mount_root: &Path,
    path: &Path,
    lookup: impl Fn(&Path) -> io::Result<Option<rustix::fs::FileType>>,
    parents: &mut BTreeSet<PathBuf>,
    missing_parents: &mut HashSet<PathBuf>,
) -> Result<PathBuf> {
    let target = match path.strip_prefix(&root.root) {
        Ok(suffix) if !suffix.as_os_str().is_empty() => mount_root.join(suffix),
        Ok(_) => mount_root.to_owned(),
        Err(_) => path.to_owned(),
    };
    let suffix = target.strip_prefix(mount_root).unwrap_or(&target);
    if suffix.to_str().is_none() {
        return Err(CodexErr::Fatal(
            "sandbox read-only mount path must be valid UTF-8".into(),
        ));
    }
    // Find the first missing entry in the tree Bubblewrap will mount.
    // A lookup by host name could see a replacement and omit an ancestor bind.
    let mut mask = target.as_path();
    for path in target.ancestors() {
        let Some(kind) = lookup(path)? else {
            mask = path;
            continue;
        };
        // A concurrent launch can already be masking a missing parent with a file.
        if path != target && kind != rustix::fs::FileType::Directory {
            if crate::linux_run_main::active_synthetic_target(path).is_none() {
                return Err(io::Error::from(rustix::io::Errno::NOTDIR).into());
            }
            mask = path;
        }
        break;
    }
    for dir in mask.ancestors().skip(1) {
        let Ok(suffix) = dir.strip_prefix(mount_root) else {
            break;
        };
        if suffix.as_os_str().is_empty() {
            break;
        }
        if root.is_path_writable(&root.root.as_path().join(suffix)) {
            parents.insert(dir.to_owned());
        }
    }
    if mask == target {
        return Ok(target);
    }
    missing_parents.insert(mask.to_owned());
    Ok(mask.to_owned())
}
