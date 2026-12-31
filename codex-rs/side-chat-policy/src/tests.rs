use super::Continuation;
use super::Handoff;
use super::LaunchError;

#[test]
fn ag_continuation_rechecks_the_original_side_chat_before_dispatch() {
    for (displayed, side) in [(None, true), (Some(2), true), (Some(1), false)] {
        let result = Continuation::check(1, displayed, side, || panic!("stale chat"));
        assert_eq!(result, Continuation::Stale);
    }
    assert_eq!(
        Continuation::check(1, Some(1), true, || true),
        Continuation::Busy
    );
    assert_eq!(
        Continuation::check(1, Some(1), true, || false),
        Continuation::Ready
    );
}

#[test]
fn ag_unconfirmed_launch_waits_for_the_saved_session_without_opening_it_twice() -> Result<(), String>
{
    let rejected = LaunchError::Rejected("rejected".into());
    assert_eq!(
        Handoff::after_launch(Err(rejected)).err().as_deref(),
        Some("rejected")
    );
    let uncertain = || Handoff::after_launch(Err(LaunchError::Unconfirmed("timeout".into())));
    uncertain()?.finish(Ok(()))?;
    assert_eq!(
        uncertain()?.finish(Err("missing".into())),
        Err("timeout".into())
    );
    assert_eq!(
        Handoff::after_launch(Ok(()))?.finish(Err("missing".into())),
        Err("missing".into())
    );
    Ok(())
}
