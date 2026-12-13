// [ag] The CLI and daemon share signature, checksum, and version checks.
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
use std::time::Duration;
use tar::Archive;

pub const RELEASES: &str = "https://github.com/agoodkind/codex/releases";
pub const UPSTREAM: &str = "https://github.com/openai/codex/releases/latest";
pub const TAG_PREFIX: &str = "https://github.com/openai/codex/releases/tag/rust-v";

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

fn request(url: &str, seconds: u64) -> Result<ureq::http::Response<ureq::Body>> {
    use ureq::tls::RootCerts;
    use ureq::tls::TlsConfig;
    use ureq::tls::TlsProvider;

    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .max_redirects(if url == UPSTREAM { 0 } else { 10 })
        .build()
        .new_agent();
    agent
        .get(url)
        .call()
        .with_context(|| format!("Cannot fetch {url}"))
}

pub fn metadata(url: &str) -> Result<Vec<u8>> {
    let mut response = request(url, 15)?;
    if url == UPSTREAM {
        ensure!(
            response.status().is_redirection(),
            "Expected a stable release redirect"
        );
        let location = response
            .headers()
            .get(ureq::http::header::LOCATION)
            .context("Missing stable release URL")?;
        return Ok(location.as_bytes().to_vec());
    }
    ensure!(response.status().is_success(), "Cannot fetch {url}");
    let limit = if url.starts_with(TAG_PREFIX) {
        2 * 1024 * 1024
    } else {
        65_536
    };
    Ok(response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

pub fn download(url: &str) -> Result<File> {
    let mut response = request(url, 300)?;
    ensure!(response.status().is_success(), "Cannot download {url}");
    let mut archive = tempfile::tempfile()?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(512 * 1024 * 1024)
        .reader();
    io::copy(&mut reader, &mut archive)?;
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
            r#"anchor apple generic and identifier "{identifier}" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and notarized"#
        ))
    }
}

pub enum Check<'a> {
    Signature(&'a Path, Signer),
    Version(&'a Path, &'a str),
}

#[cfg(target_os = "macos")]
pub fn executable_version(path: &Path) -> Result<String> {
    use object::Object;
    use object::ObjectSection;
    use object::read::ReadCache;
    use object::read::macho::MachOFile64;

    let data = ReadCache::new(File::open(path)?);
    let binary = MachOFile64::<object::Endianness, _>::parse(&data)?;
    ensure!(
        binary.architecture() == object::Architecture::Aarch64,
        "Expected an Apple Silicon CLI"
    );
    let section = binary
        .section_by_name("__codex_version")
        .context("Missing fork version in the CLI")?;
    ensure!(section.size() <= 128, "Invalid CLI version length");
    let version = std::str::from_utf8(section.data()?)?;
    ensure!(
        crate::managed_install::release_version(version).is_some(),
        "Invalid CLI fork version"
    );
    Ok(version.to_owned())
}

// [ag] A file can fail to meet its signing requirement if macOS has not
// cached its notarization ticket.
#[cfg(any(target_os = "macos", test))]
fn verify_with_ticket(
    mut meets_requirement: impl FnMut() -> Result<bool>,
    lookup: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if !meets_requirement()? {
        lookup()?;
        ensure!(
            meets_requirement()?,
            "macOS rejected the signing requirement after the notarization check"
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn check_notarization(path: &Path) -> Result<()> {
    let output = std::process::Command::new("/usr/bin/codesign")
        .args([
            "--verify",
            "--strict",
            "--all-architectures",
            "--check-notarization",
        ])
        .arg(path)
        .output()
        .context("Cannot run /usr/bin/codesign")?;
    ensure!(
        output.status.success(),
        "codesign could not verify notarization ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn verify(check: Check<'_>) -> Result<()> {
    use core_foundation::url::CFURL;
    use security_framework::os::macos::code_signing::Flags;
    use security_framework::os::macos::code_signing::SecRequirement;
    use security_framework::os::macos::code_signing::SecStaticCode;

    match check {
        Check::Version(cli, expected) => {
            ensure!(
                executable_version(cli)? == expected,
                "Expected CLI version {expected}"
            );
        }
        Check::Signature(path, signer) => {
            let url = CFURL::from_path(path, false).context("Invalid code path")?;
            let requirement = signer
                .requirement(option_env!("CODEX_FORK_TEAM_ID"))?
                .parse::<SecRequirement>()?;
            let flags = Flags::STRICT_VALIDATE | Flags::CHECK_ALL_ARCHITECTURES;
            verify_with_ticket(
                || {
                    // Apple's CSCommon.h defines errSecCSReqFailed.
                    const ERR_SEC_CS_REQ_FAILED: i32 = -67050;
                    let code = SecStaticCode::from_path(&url, Flags::NONE)?;
                    match code.check_validity(flags, &requirement) {
                        Ok(()) => Ok(true),
                        Err(error) if error.code() == ERR_SEC_CS_REQ_FAILED => Ok(false),
                        Err(error) => Err(error.into()),
                    }
                },
                || check_notarization(path),
            )
            .with_context(|| {
                format!(
                    "Signature or notarization check failed for {}",
                    path.display()
                )
            })?;
        }
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub fn verify(_: Check<'_>) -> Result<()> {
    anyhow::bail!("Fork verification requires macOS")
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
    let expected = format!("{}+ag.{}", manifest.upstream, manifest.revision);
    verify_file(Check::Version(&payload.join("bin/codex"), &expected))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_verifies_uncached_notarization_once() -> Result<()> {
        let mut checks = 0;
        let mut lookups = 0;
        verify_with_ticket(
            || {
                checks += 1;
                Ok(checks == 2)
            },
            || {
                lookups += 1;
                Ok(())
            },
        )?;
        assert_eq!((checks, lookups), (2, 1));
        verify_with_ticket(|| Ok(true), || panic!("Ticket already available"))?;
        Ok(())
    }

    #[test]
    fn ag_rejects_failed_notarization_and_invalid_signatures() {
        let mut checks = 0;
        let result = verify_with_ticket(
            || {
                checks += 1;
                Ok(false)
            },
            || anyhow::bail!("Ticket lookup failed"),
        );
        assert!(result.is_err());
        assert_eq!(checks, 1);
        assert!(verify_with_ticket(|| Ok(false), || Ok(())).is_err());
        assert!(
            verify_with_ticket(
                || anyhow::bail!("Damaged signature"),
                || panic!("Cannot repair a damaged signature with a ticket"),
            )
            .is_err()
        );
    }
}
