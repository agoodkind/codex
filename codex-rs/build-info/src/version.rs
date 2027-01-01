use super::*;

/// Parse a stable upstream or fork release for numeric update ordering.
pub fn release_version(value: &str) -> Option<(Version, u64)> {
    let mut version = Version::parse(value).ok()?;
    if !version.pre.is_empty() {
        return None;
    }
    if version.build.is_empty() {
        return Some((version, 0));
    }
    let revision = version.build.as_str().strip_prefix("ag.")?;
    let number = revision.parse::<u64>().ok()?;
    if number == 0 || revision != number.to_string() {
        return None;
    }
    version.build = semver::BuildMetadata::EMPTY;
    Some((version, number))
}

/// Parse a fork release or its GitHub tag.
pub fn fork_version(value: &str) -> Option<(Version, u64)> {
    let release = release_version(value.strip_prefix('v').unwrap_or(value))?;
    (release.1 > 0).then_some(release)
}

#[cfg(test)]
mod tests;
