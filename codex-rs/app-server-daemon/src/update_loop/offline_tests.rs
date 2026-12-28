use super::*;
use pretty_assertions::assert_eq;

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
