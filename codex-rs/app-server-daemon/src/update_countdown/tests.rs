use super::*;
use pretty_assertions::assert_eq;

#[cfg(target_os = "macos")]
#[test]
fn ag_countdown_identifies_the_release_installed_in_the_shared_cli_package() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("packages/app-server-daemon");
    let version = "0.180.0+ag.142";
    let release = format!("{version}-{}", crate::FORK_TARGET);
    let countdown = Countdown::start(directory.path(), &root, &release)?;
    assert_eq!(countdown.state.version, version);
    assert!(countdown.state.restart_cli);
    drop(countdown);

    let daemon_only = directory.path().join("packages/standalone");
    let countdown = Countdown::start(directory.path(), &daemon_only, &release)?;
    assert_eq!(countdown.state.version, version);
    assert!(!countdown.state.restart_cli);
    Ok(())
}

#[test]
fn ag_local_terminals_share_one_deadline_and_postponement() -> Result<()> {
    let home = tempfile::tempdir()?;
    let directory = home.path().join(crate::STATE_DIR_NAME);
    fs::create_dir(&directory)?;
    let started = 100;
    let mut owner = Countdown::start_at(
        &directory,
        "0.180.0+ag.142".to_owned(),
        /*restart_cli*/ true,
        started,
    )?;

    let first = status(home.path())?.expect("first terminal observes the countdown");
    let second = status(home.path())?.expect("a later terminal observes the countdown");
    let original_deadline = started + millis(COUNTDOWN_DURATION);
    assert_eq!(first, second);
    assert_eq!(
        first.phase,
        UpdatePhase::Countdown {
            deadline_ms: original_deadline,
        }
    );

    let postponed = started + 1000;
    assert!(!postpone_with_clock(&directory, Uuid::new_v4(), || {
        postponed
    })?);
    assert!(postpone_with_clock(&directory, first.id, || postponed)?);
    let later_deadline = postponed + millis(POSTPONEMENT);
    assert_eq!(
        status(home.path())?.expect("updated deadline").phase,
        UpdatePhase::Countdown {
            deadline_ms: later_deadline,
        },
    );
    assert_eq!(
        owner.commit_or_wait(original_deadline)?,
        Some(Duration::from_millis(later_deadline - original_deadline)),
    );
    assert!(!postpone_with_clock(&directory, second.id, || {
        later_deadline
    })?);
    assert_eq!(owner.commit_or_wait(later_deadline)?, None);
    assert_eq!(
        status(home.path())?.expect("active install").phase,
        UpdatePhase::Updating,
    );
    assert!(!postpone_with_clock(&directory, second.id, || {
        later_deadline
    })?);
    owner.finish(/*installed*/ true);
    assert_eq!(
        status(home.path())?.expect("update result").phase,
        UpdatePhase::Finished { installed: true },
    );
    Ok(())
}

#[test]
fn ag_releasing_the_update_owner_cancels_a_pending_countdown() -> Result<()> {
    let home = tempfile::tempdir()?;
    let directory = home.path().join(crate::STATE_DIR_NAME);
    fs::create_dir(&directory)?;
    let owner = Countdown::start_at(
        &directory,
        "0.180.0+ag.142".to_owned(),
        /*restart_cli*/ false,
        100,
    )?;
    let active = status(home.path())?.expect("active countdown");
    drop(owner);
    assert_eq!(
        status(home.path())?,
        Some(UpdateCountdown {
            phase: UpdatePhase::Finished { installed: false },
            ..active.clone()
        }),
    );
    write_state(&directory, &active)?;
    assert_eq!(status(home.path())?, None);
    assert!(!postpone_with_clock(&directory, active.id, || 101)?);
    Ok(())
}
