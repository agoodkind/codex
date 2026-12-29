use super::TerminalOwner;
use super::TerminalReady;
use crate::session::tests::make_session_and_context;
use futures::poll;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn ag_only_recovery_waits_for_the_original_terminal() {
    let (session, turn) = make_session_and_context().await;
    let cancel = CancellationToken::new();
    let wait = || Box::pin(session.wait_for_recovered_terminal(&turn, &cancel));
    let store = &session.services.thread_extension_data;
    store.insert(TerminalOwner([1; 32]));
    assert!(poll!(wait()).is_ready());
    turn.turn_metadata_state
        .set_turn_trigger("daemon_recovery".into());
    tokio::time::pause();
    let mut pending = wait();
    assert!(poll!(&mut pending).is_pending());
    let ready = store.get::<TerminalReady>().expect("terminal wait");
    ready.0.notify_one();
    assert!(poll!(&mut pending).is_ready());

    ready.0.notify_one();
    assert!(poll!(wait()).is_ready());
    let mut unattended = wait();
    assert!(poll!(&mut unattended).is_pending());
    tokio::time::advance(Duration::from_secs(4)).await;
    assert!(poll!(&mut unattended).is_pending());
    tokio::time::timeout(Duration::from_secs(2), unattended)
        .await
        .expect("an unattended chat must continue");
    cancel.cancel();
    assert!(poll!(wait()).is_ready());
    store.remove::<TerminalOwner>();
    let fresh = CancellationToken::new();
    assert!(poll!(Box::pin(session.wait_for_recovered_terminal(&turn, &fresh))).is_ready());
}
