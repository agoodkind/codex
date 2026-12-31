//! [ag] Assess the signed image before checking the individual code signatures.

use super::Check;
use super::Signer;
use super::VerificationFailure;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::fs;
use std::fs::File;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

pub(super) fn extract_archive(
    payload: &Path,
    mut archive: File,
    verify: &impl Fn(Check<'_>) -> Result<()>,
) -> Result<()> {
    let work = tempfile::tempdir()?;
    let image = work.path().join("codex.dmg");
    io::copy(&mut archive, &mut File::create_new(&image)?)?;
    verify(Check::DiskImage(&image, &mut |package| {
        copy_package(package, payload, Path::new(""), &mut (1_u64 << 30), verify)
    }))
    .context(VerificationFailure::Signature)
}

fn run(command: &mut Command) -> Result<()> {
    let output = command
        .output()
        .with_context(|| format!("Cannot run {command:?}"))?;
    ensure!(
        output.status.success(),
        "{command:?} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

pub(super) fn assess_and_mount(
    image: &Path,
    copy: &mut dyn FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let team = option_env!("CODEX_FORK_TEAM_ID").context("Build with CODEX_FORK_TEAM_ID")?;
    ensure!(
        team.len() == 10
            && team
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
        "Invalid CODEX_FORK_TEAM_ID"
    );
    let requirement = format!(
        r#"=anchor apple generic and identifier "com.agoodkind.codex.dmg" and certificate leaf[subject.OU] = "{team}" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#
    );
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R"])
        .arg(requirement)
        .arg(image))?;
    // Gatekeeper reads the stapled ticket during assessment. Mounting alone skips this step.
    run(Command::new("/usr/sbin/spctl")
        .args([
            "--assess",
            "--type",
            "open",
            "--context",
            "context:primary-signature",
        ])
        .arg(image))?;
    let mount = image.with_extension("mount");
    fs::create_dir(&mount)?;
    run(Command::new("/usr/bin/hdiutil")
        .args([
            "attach",
            "-readonly",
            "-nobrowse",
            "-noautoopen",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(image))?;
    let package = mount.join("package");
    let result = copy(&package);
    run(Command::new("/usr/sbin/diskutil").arg("eject").arg(&mount))?;
    result
}

fn copy_package(
    source: &Path,
    payload: &Path,
    relative: &Path,
    remaining: &mut u64,
    verify: &impl Fn(Check<'_>) -> Result<()>,
) -> Result<()> {
    ensure!(
        fs::symlink_metadata(source)?.is_dir(),
        "Invalid disk image package"
    );
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = relative.join(entry.file_name());
        let destination = payload.join(&path);
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            fs::create_dir(&destination)?;
            copy_package(&entry.path(), payload, &path, remaining, verify)?;
            continue;
        }
        ensure!(
            metadata.is_file(),
            "Disk image contains a link or special file"
        );
        *remaining = remaining
            .checked_sub(metadata.len())
            .context("Package exceeds 1 GiB")?;
        let executable = metadata.permissions().mode() & 0o111 != 0;
        let mode = if executable { 0o755 } else { 0o644 };
        let mut file = File::create_new(&destination)?;
        io::copy(&mut File::open(entry.path())?, &mut file)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        drop(file);
        if executable || super::is_library(&destination) {
            verify(Check::Signature(&destination, Signer::for_path(&path)?))?;
        }
    }
    Ok(())
}
