use super::rejection::RECHECK;
use super::*;
use pretty_assertions::assert_eq;
use std::os::unix::fs::PermissionsExt;

const VERSION: &str = "1.0.0+ag.2";

fn script(dir: &Path, body: &str) -> Result<std::path::PathBuf> {
    let path = dir.join("codex");
    fs::write(&path, format!("#!/bin/sh\n{body}\n"))?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    Ok(path)
}

#[test]
fn ag_config_check_reports_the_reason_without_quoting_the_file() -> Result<()> {
    let home = tempfile::tempdir()?;
    let cli = script(
        home.path(),
        r#"test "$1 $2" = "features list" || exit 0
grep -q old "$CODEX_HOME/config.toml" || exit 0
cat >&2 <<'END'
Error: failed to load bootstrap configuration

Caused by:
    Replace old with new.
      |
    3 | token = "secret"
      | ^^^^^
END
exit 1"#,
    )?;
    fs::write(home.path().join("config.toml"), "old = 1")?;
    let error = check_config(&cli, VERSION, home.path(), home.path()).unwrap_err();
    assert_eq!(
        error.downcast_ref::<ConfigRejected>(),
        Some(&ConfigRejected {
            version: VERSION.into(),
            reason: "Replace old with new.".into(),
        })
    );
    fs::write(home.path().join("config.toml"), "new = 1")?;
    check_config(&cli, VERSION, home.path(), home.path())
}

#[test]
fn ag_config_check_separates_a_crash_from_a_rejected_config() -> Result<()> {
    let home = tempfile::tempdir()?;
    let cli = script(home.path(), "kill -SEGV $$")?;
    let error = check_config(&cli, VERSION, home.path(), home.path()).unwrap_err();
    assert!(error.downcast_ref::<ConfigRejected>().is_none(), "{error}");
    Ok(())
}

#[test]
fn ag_config_rejection_expires_when_the_file_or_release_changes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    let config = home.path().join("config.toml");
    fs::write(&config, "old = 1")?;
    let now = SystemTime::now();
    let rejected = ConfigRejected {
        version: VERSION.into(),
        reason: "Replace old with new.".into(),
    };
    let recorded = |version: &str, now| recorded_rejection(root.path(), home.path(), version, now);
    assert_eq!(recorded(VERSION, now)?, None);
    record_rejection(root.path(), home.path(), &rejected, now)?;
    assert_eq!(recorded(VERSION, now)?, Some(rejected));
    assert_eq!(recorded("1.0.0+ag.3", now)?, None);
    assert_eq!(recorded(VERSION, now + RECHECK)?, None);
    fs::write(&config, "renamed = 1")?;
    assert_eq!(recorded(VERSION, now)?, None);
    Ok(())
}
