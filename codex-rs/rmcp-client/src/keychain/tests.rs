use super::*;
use pretty_assertions::assert_eq;

fn assert_quiet(home: &Path) -> Result<()> {
    let result = request_with(
        home,
        false,
        || panic!("unexpected startup question"),
        |_, _| panic!("unexpected Keychain access"),
    )?;
    assert_eq!(result, None);
    Ok(())
}

#[test]
fn ag_keychain_denial_stops_remaining_dialogs_until_manual_retry() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path();
    pending(home, Item::Encrypted)?;
    pending(home, Item::Direct("github".into()))?;
    pending(home, Item::Direct("github".into()))?;

    let mut dialogs = Vec::new();
    request_with(
        home,
        false,
        || Ok(AccessChoice::Proceed),
        |item, interactive| {
            if interactive {
                dialogs.push(item.clone());
            }
            Ok(true)
        },
    )?;
    assert_eq!(dialogs.len(), 1);
    pending(home, Item::ForkEncrypted)?;
    assert_quiet(home)?;

    let mut retries = Vec::new();
    request_with(
        home,
        true,
        || Ok(AccessChoice::Proceed),
        |item, interactive| {
            if interactive {
                retries.push(item.clone());
            }
            Ok(!interactive)
        },
    )?;
    assert_eq!(
        retries,
        vec![
            Item::Direct("github".into()),
            Item::Encrypted,
            Item::ForkEncrypted
        ]
    );
    // A later daemon check may still need permission after Allow Once.
    pending(home, Item::Encrypted)?;
    assert_quiet(home)?;
    Ok(())
}

#[test]
fn ag_keychain_reminder_preferences_survive_restart() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path();
    pending(home, Item::ForkDirect("gitlab".into()))?;
    let blocked = |_: &Item, interactive: bool| {
        assert!(!interactive);
        Ok(true)
    };
    for choice in [AccessChoice::Later, AccessChoice::Never] {
        assert!(request_with(home, false, || Ok(choice), blocked)?.is_some());
    }
    assert_quiet(home)?;
    request_with(home, true, || Ok(AccessChoice::Later), blocked)?;
    assert!(request_with(home, false, || Ok(AccessChoice::Later), blocked)?.is_some());
    Ok(())
}

#[test]
fn ag_keychain_overlapping_launches_share_one_question_and_keep_new_requests() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path();
    pending(home, Item::Encrypted)?;
    request_with(
        home,
        false,
        || {
            assert_quiet(home).map_err(io::Error::other)?;
            pending(home, Item::ForkEncrypted).map_err(io::Error::other)?;
            Ok(AccessChoice::Proceed)
        },
        |item, interactive| {
            assert_eq!(item, &Item::Encrypted);
            Ok(!interactive)
        },
    )?;
    let result = request_with(
        home,
        false,
        || Ok(AccessChoice::Later),
        |item, interactive| {
            assert_eq!(item, &Item::ForkEncrypted);
            assert!(!interactive);
            Ok(true)
        },
    )?;
    assert!(result.is_some());
    Ok(())
}

#[test]
fn ag_keychain_ignores_missing_or_already_accessible_items() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path();
    pending(home, Item::Direct("github".into()))?;
    let result = request_with(
        home,
        false,
        || panic!("unexpected question for a resolved item"),
        |_, interactive| {
            assert!(!interactive);
            Ok(false)
        },
    )?;
    assert_eq!(result, None);
    assert_quiet(home)?;
    Ok(())
}

#[test]
fn ag_keychain_logout_blocks_shared_reuse_and_removes_pending_requests() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path();
    pending(home, Item::Direct("github".into()))?;
    pending(home, Item::ForkDirect("github".into()))?;
    pending_encrypted(home, "github".into())?;
    stop_sharing(home, "github")?;
    pending(home, Item::Direct("github".into()))?;
    assert_quiet(home)?;
    assert!(!sharing_allowed(home, "github")?);
    assert!(sharing_allowed(home, "gitlab")?);
    pending_encrypted(home, "github".into())?;
    assert_quiet(home)?;
    request_with(
        home,
        true,
        || Ok(AccessChoice::Proceed),
        |_, _| panic!("logout should clear pending requests"),
    )?;
    assert!(sharing_allowed(home, "github")?);
    Ok(())
}

#[test]
fn ag_keychain_remembers_grants_until_they_need_renewal() -> Result<()> {
    let home = tempfile::tempdir()?;
    let home = home.path();
    pending(home, Item::ForkEncrypted)?;
    let mut granted = false;
    request_with(
        home,
        false,
        || Ok(AccessChoice::Proceed),
        |_, interactive| {
            granted |= interactive;
            Ok(!granted)
        },
    )?;
    assert!(granted);
    assert_quiet(home)?;
    pending(home, Item::ForkEncrypted)?;
    let status = request_with(home, false, || Ok(AccessChoice::Later), |_, _| Ok(true))?;
    assert!(status.is_some());
    Ok(())
}
