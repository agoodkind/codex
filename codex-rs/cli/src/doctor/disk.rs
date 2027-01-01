use std::io;
use std::path::Path;

use codex_core::config::Config;

use super::CheckStatus;
use super::DoctorCheck;
use super::DoctorIssue;
use super::find_codex_home;

mod capacity; // [ag]

pub(super) fn check(config: Option<&Config>, cwd: &Path) -> DoctorCheck {
    let home = config
        .map(|config| config.codex_home.as_path().to_path_buf())
        .or_else(|| find_codex_home().ok().map(Into::into))
        .or_else(|| std::env::var_os("CODEX_HOME").map(Into::into));

    check_with_paths(home.as_deref(), cwd, available_space)
}

fn check_with_paths(
    home: Option<&Path>,
    cwd: &Path,
    measure: impl Fn(&Path) -> io::Result<u64>,
) -> DoctorCheck {
    let home = home.and_then(|path| std::path::absolute(path).ok());
    let measurements =
        [("CODEX_HOME", home.as_deref()), ("worktree", Some(cwd))].map(|(label, path)| {
            let available = path
                .and_then(|path| path.ancestors().find(|ancestor| ancestor.is_dir()))
                .map(&measure)
                .unwrap_or_else(|| Err(io::ErrorKind::NotFound.into()));
            (label, available)
        });
    capacity::report(measurements)
}

#[cfg(unix)]
fn available_space(path: &Path) -> io::Result<u64> {
    use std::ffi::CString;
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;

    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    let mut stats = MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let stats = unsafe { stats.assume_init() };
    if stats.f_files > 0 && stats.f_favail == 0 {
        return Ok(0);
    }
    u64::try_from(u128::from(stats.f_bavail) * u128::from(stats.f_frsize))
        .map_err(|_| io::Error::other("available disk space exceeds u64"))
}

#[cfg(windows)]
fn available_space(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let mut path = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if path.last() != Some(&u16::from(b'\\')) {
        path.push(u16::from(b'\\'));
    }
    path.push(0);
    let mut available = 0;
    if unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }

    Ok(available)
}

#[cfg(not(any(unix, windows)))]
fn available_space(_path: &Path) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "filesystem capacity is unavailable on this platform",
    ))
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;
