use super::*;
use crate::update_loop::fork::rolling::CUTOVER;
use crate::update_loop::fork::rolling::FORCE;
use crate::update_loop::fork::rolling::RETIRE;
use pretty_assertions::assert_eq;
use std::future::pending;

#[test]
fn ag_offline_recovery_lists_chat_locks_without_reading_rollouts() -> Result<()> {
    let root = tempfile::tempdir()?;
    assert!(writer_ids(root.path())?.is_empty());
    let locks = root.path().join("thread-writer-locks");
    std::fs::create_dir(&locks)?;
    for name in ["second.lock", "first.lock", ".coordination.lock", "other"] {
        std::fs::write(locks.join(name), "")?;
    }
    assert_eq!(writer_ids(root.path())?, ["first", "second"]);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_offline_recovery_preserves_the_retirement_budget() -> Result<()> {
    let end = Instant::now() + CUTOVER;
    let stalled = pending::<Result<()>>();
    assert_eq!(request(end - RETIRE, true, stalled).await?, None);
    assert_eq!(end - Instant::now(), RETIRE);
    let stalled = pending::<Result<()>>();
    assert_eq!(request(end - FORCE, true, stalled).await?, None);
    assert_eq!(end - Instant::now(), FORCE);
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_offline_recovery_requires_a_verified_writer_for_transport_errors() -> Result<()> {
    let end = Instant::now() + CUTOVER;
    let disconnected = || std::future::ready(Err::<(), _>(anyhow::anyhow!("disconnected")));
    assert!(request(end, false, disconnected()).await.is_err());
    assert_eq!(request(end, true, disconnected()).await?, None);
    assert_eq!(
        request(end, true, std::future::ready(Ok("ready"))).await?,
        Some("ready")
    );
    assert_eq!(end - Instant::now(), CUTOVER);
    Ok(())
}
