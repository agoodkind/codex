use super::*;

#[derive(Debug, PartialEq, Eq)]
pub enum Installer<'a> {
    Upstream,
    Stop,
    Fork(&'a str),
}

pub fn installer(release: &str, scheduled: bool) -> Result<Installer<'_>> {
    select(release, scheduled, APPLE_SILICON, FORK_TARGET)
}

fn select<'a>(
    release: &'a str,
    scheduled: bool,
    apple_silicon: bool,
    target: &str,
) -> Result<Installer<'a>> {
    let version = release
        .strip_suffix(target)
        .and_then(|name| name.strip_suffix('-'));
    if !apple_silicon && (target.is_empty() || version.and_then(fork_version).is_none()) {
        return Ok(Installer::Upstream);
    }
    let version = version.context("The daemon package does not match the current platform")?;
    // Only an explicit update can switch an official installation to the fork.
    if scheduled && release_version(version).is_some_and(|(_, revision)| revision == 0) {
        return Ok(Installer::Stop);
    }
    Ok(Installer::Fork(version))
}

pub fn download_source(scheduled: bool, current: &Path, target: &str) -> Option<Source> {
    if scheduled {
        return Some(Source::Scheduled);
    }
    supports_pair(current, target).then_some(Source::Manual)
}

pub struct Package {
    pub stable: bool,
    pub automatic: bool,
}

impl Package {
    pub fn classify(version: &str, target: &str, missing: bool) -> Self {
        let stable = release_version(version).is_some_and(|(version, revision)| {
            (FORK_UPDATES || revision == 0)
                && (version.major, version.minor, version.patch) != (0, 0, 0)
        });
        Self {
            stable,
            automatic: stable
                && (APPLE_SILICON
                    || missing
                    || (fork_version(version).is_some() && target == FORK_TARGET)),
        }
    }
}

#[cfg(test)]
mod tests;
