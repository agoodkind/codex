use super::*;

#[test]
fn ag_replacement_preserves_unreadable_recovery_and_explicit_stop_archives_it() -> Result<()> {
    let state = tempfile::tempdir()?;
    let path = state.path().join("loaded-threads.json");
    std::fs::write(&path, b"{")?;
    assert_eq!(
        clear_snapshot_for_replacement(&path).unwrap_err().kind(),
        ErrorKind::InvalidData
    );
    assert_eq!(std::fs::read(&path)?, b"{");
    discard_snapshot(&path)?;
    assert!(!path.exists());
    let archive = std::fs::read_dir(state.path())?.next().unwrap()?.path();
    assert_eq!(std::fs::read(archive.join("loaded-threads.json"))?, b"{");
    Ok(())
}
