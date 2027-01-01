// [ag] Remove older fork packages only when they are idle.
use super::install::REQUIRED;
use super::stable;
use anyhow::Result;
use anyhow::ensure;
use semver::Version;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

#[cfg(target_os = "windows")]
pub(super) fn in_use(path: &Path) -> Result<bool> {
    match fs::OpenOptions::new().write(true).open(path) {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error)
            if error.kind() == std::io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(32) =>
        {
            Ok(true)
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn in_use(path: &Path) -> Result<bool> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    unsafe extern "C" {
        fn proc_listpidspath(
            kind: u32,
            info: u32,
            path: *const libc::c_char,
            flags: u32,
            buffer: *mut libc::c_void,
            size: libc::c_int,
        ) -> libc::c_int;
    }
    const PROC_ALL_PIDS: u32 = 1;
    let name = CString::new(path.as_os_str().as_bytes())?;
    let mut pid: libc::pid_t = 0;
    // libproc writes at most one PID. Any match prevents removal.
    let bytes = unsafe {
        proc_listpidspath(
            PROC_ALL_PIDS,
            0,
            name.as_ptr(),
            0,
            std::ptr::from_mut(&mut pid).cast(),
            size_of::<libc::pid_t>() as libc::c_int,
        )
    };
    if bytes < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(bytes != 0)
}

#[cfg(target_os = "linux")]
pub(super) fn in_use(path: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let uid = fs::metadata("/proc/self")?.uid();
    // [ag] A later match proves use. An incomplete scan cannot prove a package is idle.
    let mut denied = None;
    for process in fs::read_dir("/proc")? {
        let process = process?;
        if process
            .file_name()
            .to_string_lossy()
            .parse::<u32>()
            .is_err()
        {
            continue;
        }
        match process.metadata() {
            Ok(metadata) if metadata.uid() == uid => {}
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        match fs::read_link(process.path().join("exe")) {
            Ok(executable) if executable == path => return Ok(true),
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                denied = Some(error);
            }
            Err(error) => return Err(error.into()),
        }
    }
    if let Some(error) = denied {
        return Err(error.into());
    }
    Ok(false)
}

#[cfg(target_os = "linux")]
#[test]
fn ag_detects_running_linux_executable() -> Result<()> {
    assert!(in_use(&std::env::current_exe()?)?);
    Ok(())
}

fn package(container: &fs::DirEntry) -> Result<Option<(PathBuf, Version, u64)>> {
    let name = container.file_name();
    let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix("package-")) else {
        return Ok(None);
    };
    if suffix.len() != 6
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        || !container.file_type()?.is_dir()
    {
        return Ok(None);
    }
    let mut children = fs::read_dir(container.path())?;
    let Some(child) = children.next().transpose()? else {
        return Ok(None);
    };
    if children.next().is_some() || !child.file_type()?.is_dir() {
        return Ok(None);
    }
    let tag = child.file_name();
    let Some(full_version) = tag.to_str().and_then(|tag| tag.strip_prefix('v')) else {
        return Ok(None);
    };
    let Some((version, number)) = tag.to_str().and_then(codex_build_info::fork_version) else {
        return Ok(None);
    };
    let path = child.path();
    let metadata = path.join("codex-package.json");
    for relative in REQUIRED.iter().copied().chain(["codex-package.json"]) {
        let file = path.join(relative);
        if !file.is_file() || file.canonicalize()? != file {
            return Ok(None);
        }
    }
    let package: serde_json::Value = serde_json::from_slice(&fs::read(metadata)?)?;
    // Early fork releases recorded only the upstream version.
    if (package["version"] != full_version && package["version"] != version.to_string())
        || package["target"] != codex_app_server_daemon::FORK_TARGET
        || package["entrypoint"] != "bin/codex"
    {
        return Ok(None);
    }
    Ok(Some((path, version, number)))
}

pub(super) fn obsolete(
    root: &Path,
    running: (&str, u64),
    in_use: impl Fn(&Path) -> Result<bool>,
) -> Result<()> {
    let root = root.canonicalize()?;
    let selected = root.join("current").canonicalize()?;
    let current = (stable(running.0)?, running.1);
    ensure!(
        super::selected_version(&root)?.as_ref() == Some(&current),
        "Selected version changed"
    );
    let mut candidates = Vec::new();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if let Some((path, version, revision)) = package(&entry)?
            && codex_release_policy::obsolete_package(
                path == selected,
                &(version, revision),
                &current,
            )
        {
            candidates.push((entry.path(), path));
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    let cli = selected.join("bin/codex");
    ensure!(
        in_use(&cli)?,
        "Cannot confirm the running fork in the process list"
    );
    'packages: for (directory, package) in candidates {
        for entry in walkdir::WalkDir::new(&package) {
            let entry = entry?;
            if entry.file_type().is_symlink()
                || entry.file_type().is_file() && in_use(entry.path())?
            {
                continue 'packages;
            }
        }
        fs::remove_dir_all(package)?;
        fs::remove_dir(directory)?;
    }
    Ok(())
}
