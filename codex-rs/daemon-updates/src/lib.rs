//! [ag] Select release packages and schedule daemon update checks.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_build_info::release_version;
use semver::Version;
use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

pub mod check;
mod executable;
pub use executable::executable_version;
pub mod handoff;
pub mod verification; // [ag]

#[cfg(test)]
mod tests;

// [ag] Linux packages use musl and Windows packages use MSVC on both architectures.
pub const FORK_TARGET: &str = if APPLE_SILICON {
    "aarch64-apple-darwin"
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    "x86_64-unknown-linux-musl"
} else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
    "aarch64-unknown-linux-musl"
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    "x86_64-pc-windows-msvc"
} else if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
    "aarch64-pc-windows-msvc"
} else {
    ""
};
pub const FORK_UPDATES: bool = !FORK_TARGET.is_empty();
pub const APPLE_SILICON: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

pub const RELEASES: &str = "https://github.com/agoodkind/codex/releases";
pub const UPSTREAM: &str = "https://github.com/openai/codex/releases/latest";
pub const MANIFEST_URL: &str =
    "https://github.com/agoodkind/codex/releases/latest/download/manifest.json";
pub const TAG_PREFIX: &str = "https://github.com/openai/codex/releases/tag/rust-v";

#[derive(Deserialize)]
#[serde(try_from = "PublishedManifest")]
pub struct Manifest {
    pub upstream: String,
    pub revision: u64,
    pub sha256: String,
    pub tag: String,
}

// [ag] Older Apple clients read the top-level checksum.
#[derive(Deserialize)]
struct PublishedManifest {
    upstream: String,
    revision: u64,
    tag: String,
    dmg_sha256: Option<String>,
    #[serde(default)]
    linux: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    windows: std::collections::BTreeMap<String, String>,
}

impl PublishedManifest {
    fn select(mut self, target: &str) -> Result<Manifest> {
        let sha256 = if target == "aarch64-apple-darwin" {
            self.dmg_sha256
                .context("Missing macOS disk image checksum")?
        } else {
            self.linux
                .remove(target)
                .or_else(|| self.windows.remove(target))
                .with_context(|| format!("Missing checksum for {target}"))?
        };
        let manifest = Manifest {
            upstream: self.upstream,
            revision: self.revision,
            tag: self.tag,
            sha256,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

impl TryFrom<PublishedManifest> for Manifest {
    type Error = anyhow::Error;

    fn try_from(value: PublishedManifest) -> Result<Self> {
        value.select(crate::FORK_TARGET)
    }
}

impl Manifest {
    pub fn archive_url(&self) -> String {
        format!(
            "{RELEASES}/download/{}/codex-{FORK_TARGET}.{ARCHIVE_EXT}",
            self.tag
        )
    }

    /// Return the validated release version without the Git tag prefix.
    pub fn version(&self) -> &str {
        let Some(version) = self.tag.strip_prefix('v') else {
            unreachable!("validated fork manifest tag")
        };
        version
    }

    pub fn validate(&self) -> Result<()> {
        let version = stable(&self.upstream)?;
        ensure!(
            self.tag.starts_with('v') && fork_version(&self.tag) == Some((version, self.revision)),
            "Fork release tag does not match its manifest"
        );
        ensure!(
            self.sha256.len() == 64
                && self
                    .sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
            "Invalid SHA-256 in the release manifest"
        );
        Ok(())
    }
}

pub use codex_build_info::fork_version;

pub fn newer_release(installed: &str, manifest: &Manifest) -> Result<Option<String>> {
    let current = release_version(installed).context("Invalid installed daemon version")?;
    manifest.validate()?;
    let version = manifest.version();
    let target = release_version(version).context("Invalid fork release version")?;
    Ok((target > current).then(|| version.to_owned()))
}

pub fn upgrade_summary(bytes: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Outcome {
        Completed,
        Reconciled,
        Restored,
        LaunchFailed,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Summary {
        previous: String,
        target: String,
        outcome: Outcome,
        elapsed_ms: u64,
        transferred: Option<u64>,
        interrupted: Option<u64>,
        forced: Option<bool>,
    }

    fn version(name: &str) -> Result<&str> {
        let version = name
            .strip_suffix("-aarch64-apple-darwin")
            .or_else(|| name.strip_suffix("-x86_64-unknown-linux-musl"))
            .or_else(|| name.strip_suffix("-aarch64-unknown-linux-musl"))
            .or_else(|| name.strip_suffix("-x86_64-pc-windows-msvc"))
            .or_else(|| name.strip_suffix("-aarch64-pc-windows-msvc"))
            .unwrap_or(name);
        release_version(version).context("Invalid daemon release version")?;
        Ok(version)
    }

    let summary: Summary = serde_json::from_slice(bytes).context("Invalid daemon update record")?;
    let previous = version(&summary.previous)?;
    let target = version(&summary.target)?;
    let mut message = match summary.outcome {
        Outcome::Completed => format!("Updated from {previous} to {target}"),
        Outcome::Reconciled => format!("Recovered the update from {previous} to {target}"),
        Outcome::Restored => format!("Restored {previous} after {target} failed"),
        Outcome::LaunchFailed => format!("Could not start {target}"),
    };
    message.push_str(&format!(" · {} ms", summary.elapsed_ms));
    if summary.forced == Some(true) {
        message.push_str(" · Forced shutdown of the previous server");
    }
    for (count, action) in [
        (summary.transferred, "transferred"),
        (summary.interrupted, "interrupted"),
    ] {
        if let Some(count) = count {
            let noun = if count == 1 { "chat" } else { "chats" };
            message.push_str(&format!(" · {count} {noun} {action}"));
        }
    }
    Ok(message)
}

pub fn stable(value: &str) -> Result<Version> {
    let version = Version::parse(value)?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty(),
        "Expected a stable upstream release"
    );
    Ok(version)
}

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const METADATA_TIMEOUT: Duration = Duration::from_secs(15);
pub const ARCHIVE_TIMEOUT: Duration = Duration::from_secs(300);

#[cfg(windows)]
pub const ENTRYPOINT: &str = "bin/codex.exe";
#[cfg(not(windows))]
pub const ENTRYPOINT: &str = "bin/codex";
#[cfg(windows)]
pub const ARCHIVE_EXT: &str = "zip";
#[cfg(target_os = "macos")]
pub const ARCHIVE_EXT: &str = "dmg";
#[cfg(not(any(windows, target_os = "macos")))]
pub const ARCHIVE_EXT: &str = "tar.gz";
#[cfg(windows)]
pub const EXECUTOR: &str = "bin/codex-exec-server.exe";
#[cfg(not(windows))]
pub const EXECUTOR: &str = "bin/codex-exec-server";
#[cfg(windows)]
pub const VOICE_HOST: &str = "codex-resources/voice/bin/codex-voice-host.exe";
#[cfg(not(windows))]
pub const VOICE_HOST: &str = "codex-resources/voice/bin/codex-voice-host";

pub const REQUIRED: &[&str] = &[
    ENTRYPOINT,
    EXECUTOR,
    #[cfg(windows)]
    "bin/codex-code-mode-host.exe",
    #[cfg(not(windows))]
    "bin/codex-code-mode-host",
    #[cfg(windows)]
    "codex-path/rg.exe",
    #[cfg(not(windows))]
    "codex-path/rg",
    VOICE_HOST,
    #[cfg(target_os = "linux")]
    "codex-resources/bwrap",
    #[cfg(windows)]
    "codex-resources/codex-command-runner.exe",
    #[cfg(windows)]
    "codex-resources/codex-windows-sandbox-setup.exe",
];

pub enum Signer {
    Fork,
    OpenAi(String),
}

impl Signer {
    pub fn for_path(path: &Path) -> Result<Self> {
        let path = path
            .to_str()
            .context("Invalid executable path")?
            .trim_start_matches("./");
        let identifier = match path {
            "bin/codex" => return Ok(Self::Fork),
            "bin/codex-exec-server" => "codex-exec-server",
            "bin/codex-code-mode-host" => "codex-code-mode-host",
            "codex-path/rg" => "com.openai.codex.rg",
            "codex-resources/voice/bin/codex-voice-host" => "com.openai.codex.voice-host",
            _ => {
                let name = path
                    .strip_prefix("codex-resources/voice/lib/")
                    .or_else(|| path.strip_prefix("codex-resources/voice/plugins/"))
                    .with_context(|| format!("Unexpected executable {path}"))?;
                ensure!(
                    name.ends_with(".dylib")
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
                    "Invalid voice library name"
                );
                return Ok(Self::OpenAi(format!("com.openai.codex.voice.{name}")));
            }
        };
        Ok(Self::OpenAi(identifier.to_owned()))
    }

    pub fn requirement(&self, fork_team: Option<&str>) -> Result<String> {
        let (team, identifier) = match self {
            Self::Fork => {
                let team = fork_team.context("Build with CODEX_FORK_TEAM_ID")?;
                ensure!(
                    team.len() == 10
                        && team
                            .bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
                    "Invalid CODEX_FORK_TEAM_ID"
                );
                (team, "com.agoodkind.codex.codex")
            }
            Self::OpenAi(identifier) => ("2DC432GLL2", identifier.as_str()),
        };
        Ok(format!(
            r#"anchor apple generic and identifier "{identifier}" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized"#
        ))
    }
}

#[derive(Debug)]
pub enum VerificationFailure {
    Checksum,
    Signature,
}

impl std::fmt::Display for VerificationFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Checksum => "Archive SHA-256 mismatch",
            Self::Signature => "The release failed signature or notarization verification",
        })
    }
}

impl std::error::Error for VerificationFailure {}
