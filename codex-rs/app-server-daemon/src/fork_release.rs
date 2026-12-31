// [ag] The CLI and daemon share signature, checksum, and version checks.
//! Verify fork packages before the CLI or the managed daemon selects a release.

mod config_check;
mod request_failure;
mod shared;
// [ag] Keep one installed executable path across macOS updates.
#[cfg(target_os = "macos")]
pub mod stable;
pub use config_check::ConfigRejected;
pub use config_check::check_config;
pub use config_check::record_rejection;
pub use config_check::recorded_rejection;
pub use shared::INTERVAL;
pub use shared::metadata;
pub(crate) use shared::open_lock_file;
pub use shared::package_root;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use flate2::read::GzDecoder;
use request_failure::ReleaseResolver;
pub(crate) use request_failure::RequestFailure;
use sha2::Digest;
use sha2::Sha256;
use std::fs;
use std::fs::File;
use std::io;
use std::io::Seek;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::Component;
use std::path::Path;
use std::time::Duration;
use std::time::SystemTime;
use tar::Archive;

pub use codex_daemon_updates::ARCHIVE_EXT;
use codex_daemon_updates::ARCHIVE_TIMEOUT;
use codex_daemon_updates::CONNECT_TIMEOUT;
pub use codex_daemon_updates::ENTRYPOINT;
use codex_daemon_updates::EXECUTOR;
pub use codex_daemon_updates::MANIFEST_URL;
use codex_daemon_updates::METADATA_TIMEOUT;
pub use codex_daemon_updates::Manifest;
pub use codex_daemon_updates::RELEASES;
pub use codex_daemon_updates::REQUIRED;
pub use codex_daemon_updates::Signer;
pub use codex_daemon_updates::TAG_PREFIX;
pub use codex_daemon_updates::UPSTREAM;
use codex_daemon_updates::VOICE_HOST;
pub(crate) use codex_daemon_updates::VerificationFailure;
pub use codex_daemon_updates::fork_version;
pub use codex_daemon_updates::stable;

pub fn installed_daemon_versions(home: &Path) -> Result<(String, Option<String>)> {
    let current = executable_version(&crate::managed_install::managed_codex_bin(home))?;
    let next = crate::update_loop::fork::replacement(home, &current)?;
    Ok((current, next))
}

/// The macOS installer publishes the shared CLI before the new daemon takes over the socket.
#[cfg(target_os = "macos")]
pub fn daemon_handoff_pending(home: &Path) -> Result<bool> {
    home.join(crate::STATE_DIR_NAME)
        .join(crate::DAEMON_PID_FILE_NAME)
        .with_extension("handoff.json")
        .try_exists()
        .context("Cannot check whether the local daemon is transferring chats")
}

/// [ag] Read the last completed update independently of the current daemon and its socket.
pub fn last_upgrade(home: &Path) -> Result<Option<String>> {
    let path = home
        .join(crate::STATE_DIR_NAME)
        .join(crate::DAEMON_PID_FILE_NAME)
        .with_extension("handoff.last.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("Cannot read the last daemon update"),
    };
    codex_daemon_updates::upgrade_summary(&bytes).map(Some)
}

fn request(
    url: &str,
    timeout: Duration,
    etag: Option<&str>,
) -> Result<ureq::http::Response<ureq::Body>> {
    use ureq::tls::RootCerts;
    use ureq::tls::TlsConfig;
    use ureq::tls::TlsProvider;

    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        // Inspect Retry-After before converting unsuccessful responses into errors.
        .http_status_as_error(false)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(timeout))
        .max_redirects(if url == UPSTREAM { 0 } else { 10 })
        .build();
    let agent = ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        ReleaseResolver,
    );
    let mut get = agent.get(url);
    if let Some(value) = etag {
        get = get.header(ureq::http::header::IF_NONE_MATCH, value);
    }
    let response = get.call().map_err(RequestFailure::from)?;
    Ok(RequestFailure::check(response, SystemTime::now())?)
}

fn read_metadata(url: &str, mut response: ureq::http::Response<ureq::Body>) -> Result<Vec<u8>> {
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
    let limit = if url.starts_with(TAG_PREFIX) || url.starts_with(&format!("{RELEASES}/tag/")) {
        2 * 1024 * 1024
    } else {
        65_536
    };
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(RequestFailure::from)
        .map_err(Into::into)
}

pub fn download(url: &str) -> Result<File> {
    let mut response = request(url, ARCHIVE_TIMEOUT, None)?;
    ensure!(response.status().is_success(), "Cannot download {url}");
    let mut archive = tempfile::tempfile()?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(512 * 1024 * 1024)
        .reader();
    io::copy(&mut reader, &mut archive)
        .map_err(ureq::Error::from)
        .map_err(RequestFailure::from)?;
    Ok(archive)
}

pub enum Check<'a> {
    Signature(&'a Path, Signer),
    Version(&'a Path, &'a str),
    /// Load the user's configuration with a new package before selecting it.
    Config(&'a Path, &'a str),
}

fn verify_config(cli: &Path, version: &str) -> Result<()> {
    let home = codex_utils_home_dir::find_codex_home()?;
    check_config(cli, version, home.as_path(), home.as_path())
}

pub fn executable_version(path: &Path) -> Result<String> {
    use object::Object;
    use object::ObjectSection;
    use object::read::ReadCache;

    let data = ReadCache::new(File::open(path)?);
    #[cfg(target_os = "macos")]
    let (binary, name) = (
        object::read::macho::MachOFile64::<object::Endianness, _>::parse(&data)?,
        "__codex_version",
    );
    #[cfg(target_os = "linux")]
    let (binary, name) = (
        object::read::elf::ElfFile64::<object::LittleEndian, _>::parse(&data)?,
        ".codex_version",
    );
    #[cfg(target_os = "windows")]
    let (binary, name) = (object::read::pe::PeFile64::parse(&data)?, ".cdxver");
    let expected = match crate::FORK_TARGET {
        "aarch64-apple-darwin" | "aarch64-unknown-linux-musl" | "aarch64-pc-windows-msvc" => {
            object::Architecture::Aarch64
        }
        "x86_64-unknown-linux-musl" | "x86_64-pc-windows-msvc" => object::Architecture::X86_64,
        _ => anyhow::bail!("Unsupported fork target"),
    };
    ensure!(
        binary.architecture() == expected,
        "Wrong CLI architecture for {}",
        crate::FORK_TARGET
    );
    let section = binary
        .section_by_name(name)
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
        Check::Config(cli, version) => verify_config(cli, version)?,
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
pub fn verify(check: Check<'_>) -> Result<()> {
    let (path, expected) = match check {
        Check::Version(path, expected) => (path, expected),
        Check::Config(path, version) => return verify_config(path, version),
        Check::Signature(_, _) => anyhow::bail!("Apple signature checks require macOS"),
    };
    ensure!(executable_version(path)? == expected, "Wrong CLI version");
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
    install_for_update(root, manifest, archive, verify_file, true)
}

pub fn install_for_update(
    root: &Path,
    manifest: &Manifest,
    archive: File,
    verify_file: impl Fn(Check<'_>) -> Result<()>,
    manual: bool,
) -> Result<()> {
    let stage = tempfile::tempdir_in(root)?;
    let payload = stage.path().join("payload");
    unpack(&payload, manifest, archive, verify_file)?;
    #[cfg(target_os = "macos")]
    if root.ends_with("packages/agoodkind") {
        return stable::install(root, stage.path(), manifest.version(), manual);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = manual;
    let container = tempfile::Builder::new()
        .prefix("package-")
        .tempdir_in(root)?;
    let package = container.path().join(&manifest.tag);
    fs::rename(&payload, &package).context("Cannot install release directory")?;
    select_release(root, &package)?;
    let _ = container.keep();
    Ok(())
}

// [ag] Share atomic package selection across Unix symlinks and Windows junctions.
pub fn select_release(root: &Path, package: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let stage = tempfile::tempdir_in(root)?;
        let selection = stage.path().join("current");
        symlink(package.strip_prefix(root)?, &selection)?;
        fs::rename(selection, root.join("current")).context("Cannot select the new package")?;
    }
    #[cfg(windows)]
    crate::prepare_install::windows::select_release(root, package)
        .context("Cannot select the new package")?;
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
        VerificationFailure::Checksum
    );
    archive.rewind()?;
    fs::create_dir(payload)?;
    extract_archive(payload, archive, &verify_file)?;
    let expected = manifest.version();
    verify_package(payload, expected)?;
    let cli = payload.join(ENTRYPOINT);
    verify_file(Check::Version(&cli, expected))?;
    verify_file(Check::Config(&cli, expected))
}

#[cfg(not(windows))]
fn extract_archive(
    payload: &Path,
    archive: File,
    verify_file: &impl Fn(Check<'_>) -> Result<()>,
) -> Result<()> {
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
        if cfg!(target_os = "macos") && (executable || is_library(&destination)) {
            verify_file(Check::Signature(&destination, Signer::for_path(&path)?))
                .context(VerificationFailure::Signature)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
fn extract_archive(
    payload: &Path,
    archive: File,
    _verify_file: &impl Fn(Check<'_>) -> Result<()>,
) -> Result<()> {
    let mut zip = zip::ZipArchive::new(archive)?;
    let mut remaining = 1024 * 1024 * 1024_u64;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let path = entry.enclosed_name().context("Unsafe archive path")?;
        let destination = payload.join(&path);
        if entry.is_dir() {
            fs::create_dir_all(&destination)?;
            continue;
        }
        ensure!(
            !entry.is_symlink(),
            "Archive contains a link or special file"
        );
        remaining = remaining
            .checked_sub(entry.size())
            .context("Archive exceeds 1 GiB")?;
        fs::create_dir_all(destination.parent().context("Missing parent directory")?)?;
        let mut file = File::create_new(&destination)?;
        io::copy(&mut entry, &mut file)?;
    }
    Ok(())
}

// [ag] Apply the same checks before installation, restart, and rollback.
pub fn verify_package(payload: &Path, expected: &str) -> Result<()> {
    // The standalone installer also accepts packages without the executor or voice host.
    for required in [EXECUTOR, VOICE_HOST] {
        let metadata = fs::symlink_metadata(payload.join(required))
            .with_context(|| format!("Missing {required}"))?;
        #[cfg(unix)]
        ensure!(
            metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
            "Invalid executable {required}"
        );
        #[cfg(not(unix))]
        ensure!(metadata.is_file(), "Invalid executable {required}");
    }
    crate::prepare_install::validate_package(payload, ENTRYPOINT)?;
    for path in REQUIRED {
        ensure!(
            !payload.join(path).is_symlink(),
            "Unexpected symlink at {path}"
        );
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&fs::read(payload.join("codex-package.json"))?)?;
    ensure!(
        metadata["target"] == crate::FORK_TARGET
            && metadata["version"] == expected
            && metadata["entrypoint"] == ENTRYPOINT,
        "Invalid fork package metadata"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_last_upgrade_preserves_unknown_counts_and_reports_forced_shutdown() -> Result<()> {
        let home = tempfile::tempdir()?;
        assert!(last_upgrade(home.path())?.is_none());
        let state = home.path().join(crate::STATE_DIR_NAME);
        fs::create_dir(&state)?;
        let path = state.join("daemon.handoff.last.json");
        let mut record = serde_json::json!({
            "previous": "0.178.0+ag.5-aarch64-apple-darwin",
            "target": "0.178.0+ag.6-aarch64-apple-darwin",
            "elapsedMs": 5012,
            "outcome": "restored",
        });
        fs::write(&path, serde_json::to_vec(&record)?)?;
        assert_eq!(
            last_upgrade(home.path())?.as_deref(),
            Some("Restored 0.178.0+ag.5 after 0.178.0+ag.6 failed · 5012 ms")
        );
        record["outcome"] = "completed".into();
        record["transferred"] = 0.into();
        record["interrupted"] = 1.into();
        record["forced"] = true.into();
        fs::write(&path, serde_json::to_vec(&record)?)?;
        assert_eq!(
            last_upgrade(home.path())?.as_deref(),
            Some(
                "Updated from 0.178.0+ag.5 to 0.178.0+ag.6 · 5012 ms · Forced shutdown of the previous server · 0 chats transferred · 1 chat interrupted"
            )
        );
        fs::write(&path, b"{}")?;
        assert!(last_upgrade(home.path()).is_err());
        Ok(())
    }

    #[test]
    fn ag_release_verification_preserves_failure_kinds() -> Result<()> {
        use flate2::Compression;
        use flate2::write::GzEncoder;

        let root = tempfile::tempdir()?;
        let payload = root.path().join("payload");
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(1);
        tar.append_data(&mut header, "bin/codex", b"x".as_slice())?;
        let bytes = tar.into_inner()?.finish()?;
        let path = root.path().join("package.tar.gz");
        fs::write(&path, &bytes)?;
        let mut manifest = Manifest {
            upstream: "1.0.0".into(),
            revision: 1,
            tag: "v1.0.0+ag.1".into(),
            sha256: "invalid".into(),
        };
        let check = || File::open(&path);
        let failure = unpack(&payload, &manifest, check()?, |_| {
            panic!("Unexpected signature check")
        })
        .unwrap_err();
        assert!(matches!(
            failure.downcast_ref::<VerificationFailure>(),
            Some(VerificationFailure::Checksum)
        ));
        manifest.sha256 = format!("{:x}", Sha256::digest(bytes));
        let failure = unpack(&payload, &manifest, check()?, |_| {
            anyhow::bail!("Invalid test signature")
        })
        .unwrap_err();
        #[cfg(target_os = "macos")]
        assert!(matches!(
            failure.downcast_ref::<VerificationFailure>(),
            Some(VerificationFailure::Signature)
        ));
        #[cfg(target_os = "linux")]
        assert!(
            failure
                .to_string()
                .contains("Missing bin/codex-exec-server")
        );
        Ok(())
    }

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
