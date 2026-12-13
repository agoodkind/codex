// [ag] Recheck the selected daemon and update policy before switching releases.
//! Install verified fork releases in the daemon's own package directory.

use super::UpdateTrigger;
use super::selected_release;
use crate::Daemon;
use crate::fork_release;
use crate::fork_release::Manifest;
use crate::fork_release::RELEASES;
use crate::managed_install::release_version;
use crate::settings::UpdaterSettings;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

const TARGET: &str = "aarch64-apple-darwin";

fn newer_release(installed: &str, manifest: &Manifest) -> Result<Option<String>> {
    let current = release_version(installed).context("Invalid installed daemon version")?;
    let version = format!("{}+ag.{}", manifest.upstream, manifest.revision);
    let target = release_version(&version).context("Invalid fork release version")?;
    ensure!(
        manifest.tag == format!("v{version}"),
        "Fork release tag does not match its manifest"
    );
    Ok((target > current).then_some(version))
}

fn stage(root: &Path, installed: &str) -> Result<Option<(tempfile::TempDir, String)>> {
    let manifest: Manifest = serde_json::from_slice(&fork_release::metadata(&format!(
        "{RELEASES}/latest/download/manifest.json"
    ))?)?;
    let Some(version) = newer_release(installed, &manifest)? else {
        return Ok(None);
    };
    let archive = fork_release::download(&format!(
        "{RELEASES}/download/{}/codex-{TARGET}.tar.gz",
        manifest.tag
    ))?;
    let stage = tempfile::tempdir_in(root)?;
    let payload = stage.path().join("payload");
    fork_release::unpack(&payload, &manifest, archive, fork_release::verify)?;
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(payload.join("codex-package.json"))?)?;
    ensure!(
        package["version"] == version
            && package["target"] == TARGET
            && package["entrypoint"] == "bin/codex",
        "Fork package metadata does not match the verified release"
    );
    symlink("bin/codex", payload.join("codex"))?;
    Ok(Some((stage, format!("{version}-{TARGET}"))))
}

pub(super) async fn install(
    daemon: &Daemon,
    root: &Path,
    installed: &str,
    trigger: UpdateTrigger<'_>,
) -> Result<()> {
    let directory = root.to_owned();
    let version = installed.to_owned();
    let result = tokio::task::spawn_blocking(move || stage(&directory, &version)).await??;
    let Some((stage, name)) = result else {
        return Ok(());
    };
    select(daemon, root, installed, trigger, stage.path(), &name).await
}

async fn select(
    daemon: &Daemon,
    root: &Path,
    installed: &str,
    trigger: UpdateTrigger<'_>,
    stage: &Path,
    name: &str,
) -> Result<()> {
    let _lock = crate::install_lock::acquire_install_lock(root).await?;
    let (current_root, previous, selected) = selected_release(daemon)?;
    ensure!(
        current_root == root
            && selected == format!("{installed}-{TARGET}")
            && daemon.is_stable_standalone_release()?,
        "The daemon package changed during download"
    );
    crate::update_policy::ensure_allowed(daemon).await?;
    ensure!(
        trigger != UpdateTrigger::Scheduled
            || UpdaterSettings::load(&daemon.settings_file)
                .await?
                .auto_update_enabled,
        "Automatic daemon updates were disabled during download"
    );
    let release = root.join("releases").join(name);
    symlink(&release, stage.join("current"))?;
    fs::write(stage.join("auto-update-version"), name)?;
    fs::rename(stage.join("payload"), &release)?;
    fs::rename(stage.join("current"), root.join("current"))?;
    fs::rename(
        stage.join("auto-update-version"),
        root.join("auto-update-version"),
    )?;
    if let Err(error) = crate::release_pruning::record_selection(root, Some(&previous)) {
        tracing::warn!(%error, "Cannot record the previous daemon release for cleanup");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_selects_fork_revisions_numerically_and_checks_the_tag() {
        let mut release = Manifest {
            upstream: "0.177.3".into(),
            revision: 10,
            tag: "v0.177.3+ag.10".into(),
            sha256: String::new(),
        };
        assert_eq!(
            newer_release("0.177.3", &release).unwrap().as_deref(),
            Some("0.177.3+ag.10")
        );
        assert!(newer_release("0.178.0", &release).unwrap().is_none());
        assert_eq!(
            newer_release("0.177.3+ag.9", &release).unwrap().as_deref(),
            Some("0.177.3+ag.10")
        );
        assert!(newer_release("0.177.3+ag.10", &release).unwrap().is_none());
        assert!(newer_release("0.178.0+ag.1", &release).unwrap().is_none());
        release.tag = "v0.177.3+ag.9".into();
        assert!(newer_release("0.177.3+ag.9", &release).is_err());
    }
}
