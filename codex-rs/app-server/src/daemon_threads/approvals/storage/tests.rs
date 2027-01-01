use super::*;

fn archived_record(codex_home: &Path) -> io::Result<Vec<u8>> {
    let archives = fs::read_dir(codex_home)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    let matched: Vec<_> = archives
        .iter()
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension.to_string_lossy().starts_with("archived-"))
        })
        .collect();
    assert_eq!(matched.len(), 1);
    fs::read(matched[0])
}

#[test]
fn ag_invalid_approval_records_are_archived_before_recovery_or_save() -> io::Result<()> {
    for bytes in [b"{".as_slice(), br#"{"schema_version":2,"approvals":[]}"#] {
        for consume_first in [false, true] {
            let home = tempfile::tempdir()?;
            let path = home.path().join(STATE_FILE);
            fs::write(&path, bytes)?;
            if consume_first {
                assert!(
                    matches!(consume(home.path(), None), Err(error) if error.kind() == io::ErrorKind::InvalidData)
                );
            }
            let thread_id = ThreadId::new();
            let question: codex_core::UpdateQuestion = serde_json::from_value(serde_json::json!({
                "id": uuid::Uuid::new_v4(),
                "turn_id": "turn",
                "call_id": "question",
                "args": {"questions": [], "isBlocking": true},
                "verify": false,
            }))?;
            let questions = vec![(thread_id, question)];
            save(
                home.path(),
                Some("new-writer".into()),
                Vec::new(),
                questions.clone(),
            )?;
            let current = consume(home.path(), Some("new-writer"))?.expect("new approval record");
            assert_eq!(current.questions, questions);
            assert!(!path.exists());
            assert!(consume(home.path(), None)?.is_none());
            assert_eq!(archived_record(home.path())?, bytes);
        }
    }
    Ok(())
}

#[test]
fn ag_pending_approval_recovery_requires_matching_writer_and_a_free_lock() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join(STATE_FILE);
    let tagged = br#"{"writer":"previous","approvals":[]}"#;
    fs::write(&path, tagged)?;
    let lock = lock(home.path())?;
    assert!(
        matches!(consume(home.path(), Some("previous")), Err(error) if error.kind() == io::ErrorKind::WouldBlock)
    );
    assert_eq!(fs::read(&path)?, tagged);
    drop(lock);
    assert!(consume(home.path(), None)?.is_none());
    assert!(consume(home.path(), Some("previous"))?.is_none());
    assert_eq!(archived_record(home.path())?, tagged);

    fs::write(&path, br#"{"approvals":[]}"#)?;
    assert!(consume(home.path(), None)?.is_some());
    assert!(consume(home.path(), None)?.is_none());
    Ok(())
}
