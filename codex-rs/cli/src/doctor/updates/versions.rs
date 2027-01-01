#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(super) fn fork_update_status(latest: &str, running: &str) -> Option<bool> {
    let target = codex_build_info::fork_version(latest)?;
    let current = codex_build_info::release_version(running)?;
    Some(target > current)
}

pub(super) fn is_newer(latest: &str, current: &str) -> Option<bool> {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => Some(latest > current),
        (Some(_), None) | (None, Some(_)) | (None, None) => None,
    }
}

pub(super) fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let mut parts = value.trim().split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests;
