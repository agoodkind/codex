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

mod manifest; // [ag]
pub use manifest::Manifest;
pub use manifest::newer_release;

pub use codex_build_info::fork_version;

mod summary; // [ag]
pub use summary::upgrade_summary;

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

mod signing; // [ag]
pub use signing::Signer;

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
