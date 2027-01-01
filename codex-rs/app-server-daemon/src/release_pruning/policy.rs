use std::ffi::OsStr;
use std::path::Path;

#[derive(serde::Deserialize)]
pub(super) struct Manifest {
    version: semver::Version,
    target: String,
    pub(super) entrypoint: String,
}

pub(super) fn preserve_release(
    path: &Path,
    selected: &Path,
    name: &OsStr,
    previous: &str,
    caller: &Path,
) -> bool {
    path == selected || name == previous || caller.starts_with(path)
}

impl Manifest {
    pub(super) fn accepts_release(&self, name: &OsStr) -> bool {
        let Some(name) = name.to_str() else {
            return false;
        };
        let local = name
            .strip_prefix("local-")
            .and_then(|value| value.strip_suffix(&format!("-{}", self.target)));
        (name == format!("{}-{}", self.version, self.target)
            || local.is_some_and(|digest| blake3::Hash::from_hex(digest).is_ok()))
            && matches!(self.entrypoint.as_str(), "bin/codex" | "bin/codex.exe")
    }
}
