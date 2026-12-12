use super::install::REQUIRED;
use super::stable;
use anyhow::Result;
use anyhow::ensure;
use semver::Version;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

// Older releases do not take a package lock. macOS reports mapped binaries and libraries as txt.
pub(super) fn mapped_files(selected: &Path) -> Result<Vec<PathBuf>> {
    ensure!(
        std::env::current_exe()?.canonicalize()? == selected,
        "Fork selection changed"
    );
    let output = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-d", "txt", "-Fn0"])
        .output()?;
    ensure!(
        output.status.success() && output.stderr.is_empty(),
        "Cannot inspect mapped files with lsof"
    );
    let mut mapped = Vec::new();
    let mut fields = output.stdout.split(|byte| *byte == 0);
    while let Some(field) = fields.next() {
        if field == b"\nftxt" {
            let Some(name) = fields.next().and_then(|field| field.strip_prefix(b"n")) else {
                anyhow::bail!("Missing mapped file name");
            };
            let path = PathBuf::from(OsStr::from_bytes(name));
            ensure!(path.is_absolute(), "Cannot resolve a mapped file");
            mapped.push(path);
        } else {
            ensure!(
                field == b"\n" || field.trim_ascii_start().starts_with(b"p"),
                "Unexpected lsof record"
            );
        }
    }
    Ok(mapped)
}

fn package(container: &fs::DirEntry) -> Result<Option<(PathBuf, Version, u64)>> {
    let name = container.file_name();
    let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix("package-")) else {
        return Ok(None);
    };
    if suffix.len() != 6
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric())
        || !container.file_type()?.is_dir()
    {
        return Ok(None);
    }
    let mut children = fs::read_dir(container.path())?;
    let Some(child) = children.next().transpose()? else {
        return Ok(None);
    };
    if children.next().is_some() || !child.file_type()?.is_dir() {
        return Ok(None);
    }
    let tag = child.file_name();
    let Some(full_version) = tag.to_str().and_then(|tag| tag.strip_prefix('v')) else {
        return Ok(None);
    };
    let Some((base, revision)) = full_version.split_once("+ag.") else {
        return Ok(None);
    };
    let (Ok(version), Ok(number)) = (stable(base), revision.parse::<u64>()) else {
        return Ok(None);
    };
    if number == 0 || revision != number.to_string() {
        return Ok(None);
    }
    let path = child.path();
    let metadata = path.join("codex-package.json");
    for relative in REQUIRED.into_iter().chain(["codex-package.json"]) {
        let file = path.join(relative);
        if !file.is_file() || file.canonicalize()? != file {
            return Ok(None);
        }
    }
    let package: serde_json::Value = serde_json::from_slice(&fs::read(metadata)?)?;
    // Early fork releases recorded only the upstream version.
    if (package["version"] != full_version && package["version"] != base)
        || package["target"] != "aarch64-apple-darwin"
        || package["entrypoint"] != "bin/codex"
    {
        return Ok(None);
    }
    Ok(Some((path, version, number)))
}

pub(super) fn obsolete(
    root: &Path,
    running: (&str, u64),
    inspect: impl FnOnce(&Path) -> Result<Vec<PathBuf>>,
) -> Result<()> {
    let root = root.canonicalize()?;
    let selected = root.join("current").canonicalize()?;
    let current = (stable(running.0)?, running.1);
    ensure!(
        selected.ends_with(format!("v{}+ag.{}", current.0, current.1)),
        "Selected version changed"
    );
    let mut candidates = Vec::new();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if let Some((path, version, revision)) = package(&entry)?
            && path != selected
            && (version, revision) < current
        {
            candidates.push((entry.path(), path));
        }
    }
    if candidates.is_empty() {
        return Ok(());
    }
    let cli = selected.join("bin/codex");
    let mapped = inspect(&cli)?;
    ensure!(
        mapped.contains(&cli),
        "Cannot confirm the running fork in the process list"
    );
    for (directory, package) in candidates {
        if !mapped.iter().any(|path| path.starts_with(&directory)) {
            fs::remove_dir_all(package)?;
            fs::remove_dir(directory)?;
        }
    }
    Ok(())
}
