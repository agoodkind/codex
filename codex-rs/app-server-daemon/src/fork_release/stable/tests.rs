use super::*;
use std::os::unix::fs::symlink;
use std::process::Command;

// Exercise actual signed Mach-O packages under a private home. The test process
// must never start or stop the daemon in the developer's home.
#[test]
#[ignore = "requires three signed packages from the macOS update suite"]
fn ag_signed_packages_keep_the_running_daemon_path() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path().canonicalize()?;
    let status = Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "fork_release::stable::tests::shared_package_worker",
            "--nocapture",
        ])
        .env("HOME", &home)
        .env("CODEX_HOME", home.join(".codex"))
        .env("CODEX_SQLITE_HOME", home.join(".codex"))
        .env("CODEX_TEST_PRIVATE_ROOT", &home)
        .env(
            "CODEX_APP_SERVER_MANAGED_CONFIG_PATH",
            home.join("managed.toml"),
        )
        .env("RUST_MIN_STACK", "16777216")
        .current_dir(&home)
        .status()?;
    ensure!(status.success(), "The isolated update test failed");
    Ok(())
}

#[tokio::test]
#[ignore = "child of ag_signed_packages_keep_the_running_daemon_path"]
async fn shared_package_worker() -> Result<()> {
    let home = PathBuf::from(std::env::var("CODEX_TEST_PRIVATE_ROOT")?).join(".codex");
    ensure!(home == PathBuf::from(std::env::var("CODEX_HOME")?) && !home.try_exists()?);
    fs::create_dir(&home)?;
    let cli = home.join("packages/agoodkind");
    let root = cli.with_file_name("app-server-daemon");
    fs::create_dir_all(root.join("releases"))?;
    let daemon = crate::Daemon::from_environment()?;
    let settings = daemon.load_settings().await?;
    let backend = crate::backend::pid_backend(daemon.backend_paths(&settings));
    let run = async {
        for key in ["CODEX_BUILD_A", "CODEX_BUILD_B", "CODEX_BUILD_C"] {
            let source = PathBuf::from(std::env::var(key)?);
            let version = executable_version(&source.join(BIN))?;
            super::super::verify_package(&source, &version)?;
            let stage = tempfile::tempdir_in(&root)?;
            let payload = stage.path().join("payload");
            ensure!(
                Command::new("/bin/cp")
                    .arg("-R")
                    .arg(&source)
                    .arg(&payload)
                    .status()?
                    .success()
            );
            if payload.join("codex").is_symlink() {
                fs::remove_file(payload.join("codex"))?;
            }
            if key == "CODEX_BUILD_A" {
                let name = format!("{version}-{}", crate::FORK_TARGET);
                let release = root.join("releases").join(&name);
                fs::rename(&payload, &release)?;
                symlink(&release, root.join("current"))?;
                fs::write(root.join("auto-update-version"), name)?;
                publish(&root, &release)?;
                daemon.start_managed_backend(&settings).await?;
            } else {
                install(&cli, stage.path(), &version, false)?;
            }
            let info = daemon.wait_until_ready().await?;
            ensure!(
                info.app_server_version == version,
                "Unexpected daemon version"
            );
            let pid = backend.active_pid().await?;
            let mut buffer = [0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            // SAFETY: The buffer has the advertised size and remains writable.
            let size = unsafe {
                libc::proc_pidpath(
                    pid.try_into()?,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                )
            };
            ensure!(size > 0, "Cannot read daemon executable path");
            let path = std::ffi::CStr::from_bytes_until_nul(&buffer)?.to_str()?;
            eprintln!("Codex {version} PID {pid} ran from {path}");
            ensure!(Path::new(path) == cli.join("current").join(BIN));
            ensure!(root.join("current").join(BIN).canonicalize()? == Path::new(path));
        }
        anyhow::Ok(())
    }
    .await;
    backend.stop().await?;
    run
}

fn package(path: &Path, contents: &str) -> Result<PathBuf> {
    fs::create_dir_all(path.join("bin"))?;
    fs::write(path.join(BIN), contents)?;
    fs::write(path.join("bin/helper"), format!("helper-{contents}"))?;
    Ok(path.to_owned())
}

#[test]
fn ag_shared_install_migrates_and_replaces_twice_at_the_same_path() -> Result<()> {
    let home = tempfile::tempdir()?;
    let packages = home.path().canonicalize()?.join("packages");
    let root = packages.join("agoodkind");
    let daemon = packages.join("app-server-daemon");
    let legacy = package(&root.join("package-old/v1"), "old")?;
    symlink("package-old/v1", root.join("current"))?;
    let bin = root.join("current").join(BIN);
    let mut running = fs::File::open(&bin)?;
    let releases = daemon.join("releases");
    let first = package(&releases.join("one"), "one")?;
    let second = package(&releases.join("two"), "two")?;
    symlink(BIN, first.join("codex"))?;
    for (release, version, old) in [(&first, "one", "old"), (&second, "two", "one")] {
        select(&daemon, &root, release)?;
        ensure!(!root.join("current").is_symlink());
        assert_eq!(bin.canonicalize()?, bin);
        assert_eq!(release.join(BIN).canonicalize()?, bin);
        assert_eq!(fs::read_to_string(&bin)?, version);
        assert_eq!(
            fs::read_to_string(root.join("current/bin/helper"))?,
            format!("helper-{version}")
        );
        assert_eq!(fs::read_to_string(previous(&root)?)?, old);
        assert_eq!(fs::metadata(&bin)?.nlink(), 1);
        let selection = daemon.join("new");
        symlink(release, &selection)?;
        fs::rename(selection, daemon.join("current"))?;
        assert!(points_to_current(release));
    }
    assert_eq!(std::io::read_to_string(&mut running)?, "old");
    assert_eq!(fs::read_to_string(legacy.join(BIN))?, "old");
    restore(&daemon, &second, &first)?;
    assert_eq!(first.join(BIN).canonicalize()?, bin);
    assert_eq!(fs::read_to_string(&bin)?, "one");
    restore(&daemon, &second, &first)?;
    assert_eq!(fs::read_to_string(&bin)?, "one");
    Ok(())
}

#[test]
fn ag_invalid_candidate_leaves_the_current_package_runnable() -> Result<()> {
    let root = tempfile::tempdir()?;
    let old = package(&root.path().join("current"), "old")?;
    let candidate = package(&root.path().join("candidate"), "new")?;
    symlink("/usr/bin/false", candidate.join("bad"))?;
    assert!(activate(root.path(), &candidate).is_err());
    assert_eq!(fs::read_to_string(old.join(BIN))?, "old");
    Ok(())
}
