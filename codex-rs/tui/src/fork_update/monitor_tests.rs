//! [ag] Exercise shared scheduling and package selection without network or clock waits.
use super::*;
use std::cell::Cell;
use std::os::unix::fs::symlink;

#[test]
fn ag_clients_share_one_hourly_check_even_after_a_failure() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path();
    let now = DateTime::<Utc>::UNIX_EPOCH;
    let lock = UpdateLock::acquire(root)?;
    assert_eq!(scheduled(root, now, None, || Ok(1))?, None);
    drop(lock);
    assert_eq!(scheduled(root, now, None, || Ok(1))?, Some(1));
    assert_eq!(scheduled(root, now, None, || Ok(2))?, None);
    assert_eq!(
        scheduled(root, now + Duration::minutes(59), None, || Ok(3))?,
        None
    );
    let next = now + Duration::hours(1);
    assert!(scheduled::<()>(root, next, None, || anyhow::bail!("offline")).is_err());
    assert_eq!(
        scheduled(root, next + Duration::seconds(1), None, || Ok(4))?,
        None
    );
    assert_eq!(
        scheduled(root, next + Duration::hours(1), None, || Ok(5))?,
        Some(5)
    );
    Ok(())
}

#[test]
fn ag_newer_chat_server_triggers_one_shared_early_check() -> Result<()> {
    let home = tempfile::tempdir()?;
    let now = DateTime::<Utc>::UNIX_EPOCH;
    let check = |server| scheduled(home.path(), now, server, || Ok(()));
    assert_eq!(check(None)?, Some(()));
    assert_eq!(check(Some("0.178.0+ag.9"))?, Some(()));
    assert_eq!(check(Some("0.178.0+ag.10"))?, Some(()));
    assert_eq!(check(Some("0.178.0+ag.10"))?, None);
    assert_eq!(check(Some("0.178.0+ag.9"))?, None);
    assert_eq!(check(None)?, None);
    Ok(())
}

fn package(root: &Path, version: &str) -> Result<PathBuf> {
    let package = root.join("package-abc123").join(format!("v{version}"));
    for name in install::REQUIRED
        .into_iter()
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
        "version": version, "target": "aarch64-apple-darwin", "entrypoint": "bin/codex"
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
        selection.changed(&root, &source, |_| panic!("checked current CLI"))?,
        None
    );
    select(&root, &candidate)?;
    assert!(
        poll_health(&root, &source, None, &mut None, &|| panic!(
            "unexpected refresh"
        ))?
        .is_none()
    );
    assert!(!root.join(CHECK_TIME).exists());
    assert!(banner_mode(&root, Some("v0.177.3+ag.10")) == Mode::Startup);
    assert!(banner_mode(&root, Some("v0.177.3+ag.11")) == Mode::Inspect);
    let signatures = Cell::new(0);
    let versions = Cell::new(0);
    let validate = |path: &Path| {
        verify_selected(&root, path, running, |cli, expected| {
            verify_package(cli, expected, |check| {
                match check {
                    install::Check::Signature(_, _) => signatures.set(signatures.get() + 1),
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
        selection.changed(&root, &source, validate)?,
        Some(candidate.clone())
    );
    assert_eq!(selection.changed(&root, &source, validate)?, None);
    assert_eq!((signatures.get(), versions.get()), (6, 1));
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
            verify_selected(&root, &candidate, running, |_, _| panic!(
                "checked non-upgrade"
            ))
            .is_err()
        );
    }
    let running = "0.177.3+ag.9";
    for check_version in [false, true] {
        let result = verify_selected(&root, &candidate, running, |cli, expected| {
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
        verify_selected(&root, &unmanaged, running, |_, _| panic!(
            "checked external CLI"
        ))
        .is_err()
    );
    Ok(())
}
