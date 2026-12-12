//! Verify fork packages before the CLI or the managed daemon selects a release.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use flate2::read::GzDecoder;
use semver::Version;
use serde::Deserialize;
use sha2::Digest;
use sha2::Sha256;
use std::fs;
use std::fs::File;
use std::io;
use std::io::Seek;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::Component;
use std::path::Path;
use std::process::Command;
use tar::Archive;

pub const RELEASES: &str = "https://github.com/agoodkind/codex/releases";
pub const UPSTREAM: &str = "https://github.com/openai/codex/releases/latest";

#[derive(Deserialize)]
pub struct Manifest {
    pub upstream: String,
    pub revision: u64,
    pub sha256: String,
    pub tag: String,
}

pub fn stable(value: &str) -> Result<Version> {
    let version = Version::parse(value)?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty(),
        "Expected a stable upstream release"
    );
    Ok(version)
}

fn request(url: &str) -> Command {
    let mut curl = Command::new("/usr/bin/curl");
    curl.args([
        "-q",
        "--silent",
        "--fail",
        "--proto",
        "=https",
        "--connect-timeout",
        "5",
        "--url",
        url,
    ]);
    curl
}

pub fn metadata(url: &str) -> Result<Vec<u8>> {
    let mut curl = request(url);
    if url == UPSTREAM {
        curl.args(["--output", "/dev/null", "--write-out", "%{redirect_url}"]);
    } else {
        curl.arg("--location");
    }
    let output = curl
        .args(["--max-time", "15", "--max-filesize", "65536"])
        .output()?;
    ensure!(output.status.success(), "Cannot fetch {url}");
    Ok(output.stdout)
}

pub fn download(url: &str) -> Result<File> {
    let archive = tempfile::tempfile()?;
    let output = request(url)
        .args([
            "--location",
            "--max-time",
            "300",
            "--max-filesize",
            "536870912",
        ])
        .stdout(archive.try_clone()?)
        .output()?;
    ensure!(output.status.success(), "Cannot download {url}");
    Ok(archive)
}

pub const REQUIRED: [&str; 5] = [
    "bin/codex",
    "bin/codex-exec-server",
    "bin/codex-code-mode-host",
    "codex-path/rg",
    "codex-resources/voice/bin/codex-voice-host",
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
            r#"=anchor apple generic and identifier "{identifier}" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized"#
        ))
    }
}

pub enum Check<'a> {
    Signature(&'a Path, Signer),
    Version(&'a Path, &'a str),
}

pub fn verify(check: Check<'_>) -> Result<()> {
    let (path, signer) = match check {
        Check::Signature(path, signer) => (path, signer),
        Check::Version(cli, expected) => {
            let output = Command::new(cli).arg("--version").output()?;
            ensure!(
                output.status.success() && String::from_utf8(output.stdout)?.trim() == expected,
                "The CLI did not report {expected}"
            );
            return Ok(());
        }
    };
    let requirement = signer.requirement(option_env!("CODEX_FORK_TEAM_ID"))?;
    ensure!(
        Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--strict",
                "--check-notarization",
                "-R",
                &requirement
            ])
            .arg(path)
            .output()?
            .status
            .success(),
        "Developer ID, Team ID, identifier or notarization check failed for {}",
        path.display()
    );
    Ok(())
}

fn is_library(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.as_encoded_bytes().eq_ignore_ascii_case(b"dylib"))
}

pub fn install(
    root: &Path,
    manifest: &Manifest,
    archive: File,
    verify_file: impl Fn(Check<'_>) -> Result<()>,
) -> Result<()> {
    let stage = tempfile::tempdir_in(root)?;
    let payload = stage.path().join("payload");
    unpack(&payload, manifest, archive, verify_file)?;
    let container = tempfile::Builder::new()
        .prefix("package-")
        .tempdir_in(root)?;
    let package = container.path().join(&manifest.tag);
    let selection = stage.path().join("current");
    symlink(package.strip_prefix(root)?, &selection)?;
    fs::rename(&payload, &package).context("Cannot install release directory")?;
    fs::rename(selection, root.join("current")).context("Cannot select the new package")?;
    let _ = container.keep();
    Ok(())
}

pub(crate) fn unpack(
    payload: &Path,
    manifest: &Manifest,
    mut archive: File,
    verify_file: impl Fn(Check<'_>) -> Result<()>,
) -> Result<()> {
    archive.rewind()?;
    let mut digest = Sha256::new();
    io::copy(&mut archive, &mut digest)?;
    ensure!(
        format!("{:x}", digest.finalize()) == manifest.sha256,
        "Archive SHA-256 mismatch"
    );
    archive.rewind()?;
    fs::create_dir(payload)?;
    let mut tar = Archive::new(GzDecoder::new(archive));
    let mut remaining = 1024 * 1024 * 1024_u64;
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_) | Component::CurDir)),
            "Unsafe archive path"
        );
        let destination = payload.join(&path);
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            fs::create_dir_all(&destination)?;
            continue;
        }
        ensure!(kind.is_file(), "Archive contains a link or special file");
        remaining = remaining
            .checked_sub(entry.size())
            .context("Archive exceeds 1 GiB")?;
        fs::create_dir_all(destination.parent().context("Missing parent directory")?)?;
        let mut file = File::create_new(&destination)?;
        io::copy(&mut entry, &mut file)?;
        let executable = entry.header().mode()? & 0o111 != 0;
        let mode = if executable { 0o755 } else { 0o644 };
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        drop(file);
        if executable || is_library(&destination) {
            verify_file(Check::Signature(&destination, Signer::for_path(&path)?))?;
        }
    }
    for required in REQUIRED {
        let metadata =
            fs::metadata(payload.join(required)).with_context(|| format!("Missing {required}"))?;
        ensure!(
            metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
            "Invalid executable {required}"
        );
    }
    ensure!(
        payload.join("codex-package.json").is_file(),
        "Missing codex-package.json"
    );
    let expected = format!("codex-cli {}+ag.{}", manifest.upstream, manifest.revision);
    verify_file(Check::Version(&payload.join("bin/codex"), &expected))?;
    Ok(())
}
