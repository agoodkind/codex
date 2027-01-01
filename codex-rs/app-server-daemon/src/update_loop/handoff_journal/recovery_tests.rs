use super::*;

#[test]
fn ag_daemon_handoff_recovers_owner_with_corrupt_optional_diagnostics() -> Result<()> {
    let state = tempfile::tempdir()?;
    let daemon = tests::test_daemon(state.path());
    let journal = tests::test_journal(state.path(), &daemon)?;
    journal.persist(&daemon)?;
    let file = path(&daemon);
    let bytes = fs::read(&file)?;
    let legacy: Journal = serde_json::from_slice(&bytes)?;
    assert_eq!(legacy.source_pid, journal.source_pid);
    let mut saved: Value = serde_json::from_slice(&bytes)?;
    saved["schema_version"] = json!(2);
    fs::write(&file, serde_json::to_vec(&saved)?)?;
    assert!(Journal::read(&daemon).is_err());
    saved.as_object_mut().unwrap().remove("schema_version");
    saved["first_failure"] = json!("verify_source");
    saved["last_failure"] = json!({"invalid": true});
    saved["repeated_failures"] = json!("invalid");
    saved["transferred"] = json!(false);
    saved["cutover_started_ms"] = json!("invalid");
    saved["forced"] = json!("invalid");
    fs::write(&file, serde_json::to_vec(&saved)?)?;
    let read = Journal::read(&daemon)?.unwrap();
    assert_eq!(read.source_pid, journal.source_pid);
    assert_eq!(read.release, journal.release);
    assert_eq!(read.failures.first(), Some("verify_source"));
    assert_eq!(read.failures.last(), None);
    assert_eq!(read.failures.repeated(), 0);
    assert!(read.transferred.is_none());
    assert!(read.cutover_started_ms.is_none());
    assert!(!read.forced);
    saved["source_pid"] = json!("invalid");
    fs::write(&file, serde_json::to_vec(&saved)?)?;
    assert!(Journal::read(&daemon).is_err());
    Ok(())
}
