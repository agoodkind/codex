//! [ag] Exercise shared scheduling and package selection without network or clock waits.
use super::*;
use std::cell::Cell;
use std::os::unix::fs::symlink;
use std::time::Instant;

#[test]
fn ag_clients_share_one_minute_even_after_a_failure() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path();
    let now = DateTime::<Utc>::UNIX_EPOCH;
    let lock = UpdateLock::acquire(root)?;
    assert_eq!(scheduled(root, now, || Ok(1))?, None);
    drop(lock);
    assert_eq!(scheduled(root, now, || Ok(1))?, Some(1));
    assert_eq!(scheduled(root, now, || Ok(2))?, None);
    assert_eq!(
        scheduled(root, now + Duration::seconds(59), || Ok(3))?,
        None
    );
    let next = now + Duration::seconds(60);
    assert!(scheduled::<()>(root, next, || anyhow::bail!("offline")).is_err());
    assert_eq!(
        scheduled(root, next + Duration::seconds(1), || Ok(4))?,
        None
    );
    assert_eq!(
        scheduled(root, next + Duration::seconds(60), || Ok(5))?,
        Some(5)
    );
    Ok(())
}

#[test]
fn ag_failed_check_does_not_republish_the_previous_build() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let now = Utc::now();
    let reason = anyhow::anyhow!("Cannot read the GitHub build status");
    record_check(dir.path(), now, Some(&reason))?;
    let error = inspect_health(dir.path())
        .err()
        .context("missing refresh failure")?;
    assert_eq!(error.to_string(), reason.to_string());
    assert!(!due(dir.path(), now)?);
    assert!(due(dir.path(), now + Duration::minutes(1))?);
    Ok(())
}

#[test]
fn ag_restart_uses_attempt_time_instead_of_server_version() -> Result<()> {
    let home = tempfile::tempdir()?;
    let now = DateTime::<Utc>::UNIX_EPOCH;
    record_check(home.path(), now, None)?;
    assert!(!due(home.path(), now + Duration::seconds(59))?);
    assert!(due(home.path(), now + Duration::seconds(60))?);
    assert!(due(home.path(), now - Duration::seconds(1))?);
    Ok(())
}

fn verify_update(
    root: &Path,
    candidate: &Path,
    running: &str,
    verify: impl FnOnce(&Path, &str) -> Result<()>,
) -> Result<()> {
    verify_selected(root, candidate, running, RestartKind::Update, verify)
}

fn package(root: &Path, version: &str) -> Result<PathBuf> {
    let package = root.join("package-abc123").join(format!("v{version}"));
    for name in install::REQUIRED
        .iter()
        .copied()
        .chain(["codex-resources/voice/lib/helper.dylib"])
    {
        let file = package.join(name);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(&file, [])?;
        if !name.ends_with(".dylib") {
            fs::set_permissions(file, fs::Permissions::from_mode(0o755))?;
        }
    }
    let manifest = serde_json::json!({
        "version": version, "target": codex_app_server_daemon::FORK_TARGET, "entrypoint": "bin/codex"
    });
    fs::write(
        package.join("codex-package.json"),
        serde_json::to_vec(&manifest)?,
    )?;
    Ok(package.join("bin/codex"))
}

fn select(root: &Path, cli: &Path) -> Result<()> {
    let link = root.join("next");
    symlink(cli.parent().unwrap().parent().unwrap(), &link)?;
    fs::rename(link, root.join("current"))?;
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn ag_open_terminal_detects_consecutive_replacements_at_the_same_path() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?.join("packages/agoodkind");
    let cli = root.join("current/bin/codex");
    fs::create_dir_all(cli.parent().unwrap())?;
    fs::write(&cli, codex_build_info::runtime_version())?;
    let mut selection = Selection::default();
    let mut inspect = || {
        selection.inspect(
            &root,
            &cli,
            Instant::now(),
            |path| Ok(fs::read_to_string(path)?),
            |_| Ok(()),
        )
    };
    assert_eq!(inspect()?, None);
    for release in ["0.180.0+ag.50", "0.180.0+ag.51"] {
        let staged = root.join("next");
        fs::write(&staged, release)?;
        fs::rename(staged, &cli)?;
        assert_eq!(inspect()?, Some(cli.clone()));
        assert_eq!(inspect()?, None);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn ag_restart_rejects_a_file_replaced_during_verification() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let candidate = package(&root, "0.177.3+ag.10")?;
    select(&root, &candidate)?;
    let result = verify_update(&root, &candidate, "0.177.3+ag.9", |path, _| {
        let staged = root.join("next");
        fs::write(&staged, "replacement")?;
        fs::rename(staged, path)?;
        Ok(())
    });
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("changed during verification")
    );
    Ok(())
}

#[test]
fn ag_client_discovers_another_installer_without_another_check() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let running = "0.177.3+ag.9";
    let source = package(&root, running)?;
    let candidate = package(&root, "0.177.3+ag.10")?;
    let mut selection = Selection::default();
    select(&root, &source)?;
    assert_eq!(
        selection.changed(&root, &source, Instant::now(), |_| panic!(
            "checked current CLI"
        ))?,
        None
    );
    select(&root, &candidate)?;
    assert!(poll_health(&root, &source, &mut None, &|| panic!("unexpected refresh"))?.is_none());
    assert!(!root.join(CHECK_TIME).exists());
    assert!(banner_mode(&root, Some("v0.177.3+ag.10")) == Mode::Startup);
    assert!(banner_mode(&root, Some("v0.177.3+ag.11")) == Mode::Inspect);
    let signatures = Cell::new(0);
    let versions = Cell::new(0);
    let validate = |path: &Path| {
        verify_update(&root, path, running, |cli, expected| {
            verify_package(cli, expected, |check| {
                match check {
                    #[cfg(target_os = "macos")]
                    install::Check::DiskImage(_, _) => panic!("Mounted an installed package"),
                    install::Check::Signature(_, _) => signatures.set(signatures.get() + 1),
                    install::Check::Config(_, _) => panic!("checked the config with the package"),
                    install::Check::Version(binary, version) => {
                        assert_eq!(binary, candidate);
                        assert_eq!(version, "0.177.3+ag.10");
                        versions.set(versions.get() + 1);
                    }
                }
                Ok(())
            })
        })
    };
    assert_eq!(
        selection.changed(&root, &source, Instant::now(), validate)?,
        Some(candidate.clone())
    );
    assert_eq!(
        selection.changed(&root, &source, Instant::now(), validate)?,
        None
    );
    assert_eq!(
        (signatures.get(), versions.get()),
        (if cfg!(target_os = "macos") { 6 } else { 0 }, 1)
    );
    select(&root, &source)?;
    assert!(validate(&candidate).is_err());
    Ok(())
}

#[test]
fn ag_cli_rollback_preserves_a_newer_selection_and_skips_the_failed_release() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let previous = package(&root, "0.177.4+ag.8")?;
    let failed = package(&root, "0.177.4+ag.9")?;
    let newer = package(&root, "0.177.4+ag.10")?;
    select(&root, &failed)?;
    restore_selection(&root, &previous, &failed, |_, _| Ok(()))?;
    assert_eq!(selected(&root)?, previous);
    assert!(failed_release(&root, "v0.177.4+ag.9")?);
    assert!(!failed_release(&root, "v0.177.4+ag.10")?);
    select(&root, &newer)?;
    restore_selection(&root, &previous, &failed, |_, _| panic!("newer selection"))?;
    assert_eq!(selected(&root)?, newer);
    Ok(())
}

#[test]
fn ag_restart_rejects_downgrades_unmanaged_packages_and_failed_verification() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let candidate = package(&root, "0.177.3+ag.10")?;
    select(&root, &candidate)?;
    for running in ["0.177.3+ag.10", "0.177.3+ag.11", "0.178.0+ag.1", "0.177.3"] {
        assert!(
            verify_update(&root, &candidate, running, |_, _| panic!(
                "checked non-upgrade"
            ))
            .is_err()
        );
    }
    let running = "0.177.3+ag.9";
    for check_version in [
        #[cfg(target_os = "macos")]
        false,
        true,
    ] {
        let result = verify_update(&root, &candidate, running, |cli, expected| {
            verify_package(cli, expected, |check| {
                ensure!(
                    matches!(check, install::Check::Version(_, _)) != check_version,
                    "invalid release"
                );
                Ok(())
            })
        });
        assert!(result.is_err());
    }
    let outside = tempfile::tempdir()?;
    let unmanaged = package(&outside.path().canonicalize()?, "0.177.3+ag.11")?;
    select(&root, &unmanaged)?;
    assert!(
        verify_update(&root, &unmanaged, running, |_, _| panic!(
            "checked external CLI"
        ))
        .is_err()
    );
    Ok(())
}

#[test]
fn ag_manual_restart_verifies_equal_and_newer_releases_and_rejects_downgrades() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let release = "0.177.3+ag.10";
    let candidate = package(&root, release)?;
    select(&root, &candidate)?;
    for running in [release, "0.177.3+ag.9"] {
        let checked = Cell::new(false);
        verify_selected(
            &root,
            &candidate,
            running,
            RestartKind::Manual,
            |cli, expected| {
                assert_eq!(cli, candidate);
                assert_eq!(expected, release);
                checked.set(true);
                Ok(())
            },
        )?;
        assert!(checked.get());
    }
    assert!(
        verify_selected(
            &root,
            &candidate,
            "0.177.3+ag.11",
            RestartKind::Manual,
            |_, _| Ok(())
        )
        .is_err()
    );
    assert!(
        verify_selected(
            &root,
            &candidate,
            release,
            RestartKind::Manual,
            |_, _| anyhow::bail!("invalid package")
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn ag_open_terminal_waits_for_the_config_and_then_restarts() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().canonicalize()?;
    let source = package(&root, "0.177.3+ag.9")?;
    let candidate = package(&root, "0.177.3+ag.10")?;
    select(&root, &candidate)?;
    let rejected: install::ConfigRejected = serde_json::from_value(serde_json::json!({
        "version":"0.177.3+ag.10", "reason":"Replace old with new."
    }))?;
    let mut selection = Selection::default();
    let start = Instant::now();
    let result = selection.changed(&root, &source, start, |_| Err(rejected.into()));
    assert!(result.is_err());
    assert_eq!(
        selection.changed(&root, &source, start, |_| panic!("checked too soon"))?,
        None
    );
    let later = start + install::INTERVAL;
    assert_eq!(
        selection.changed(&root, &source, later, |_| Ok(()))?,
        Some(candidate)
    );
    assert_eq!(
        selected(&root)?,
        root.join("current").canonicalize()?.join("bin/codex")
    );
    assert!(!failed_release(&root, "v0.177.3+ag.10")?);
    Ok(())
}
