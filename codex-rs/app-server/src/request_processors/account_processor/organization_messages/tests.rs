use super::*;

#[test]
fn ag_damaged_announcement_dismissal_preserves_other_workspaces() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join(STATE_FILE);
    std::fs::write(
        &path,
        r#"{"damaged":false,"valid":{"message_id":"notice"}}"#,
    )?;
    assert!(read_dismissal(home.path(), "damaged")?.is_none());
    assert_eq!(
        read_dismissal(home.path(), "valid")?.unwrap().message_id,
        "notice"
    );
    dismiss(home.path(), "new", "another")?;
    let saved = read_dismissals(home.path())?;
    assert_eq!(saved["damaged"], serde_json::Value::Bool(false));
    assert_eq!(saved["valid"]["message_id"], "notice");
    assert_eq!(saved["new"]["message_id"], "another");
    Ok(())
}

#[test]
fn ag_invalid_announcement_dismissal_file_survives_write_attempt() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let path = home.path().join(STATE_FILE);
    std::fs::write(&path, b"truncated")?;
    assert!(read_dismissal(home.path(), "valid")?.is_none());
    assert!(dismiss(home.path(), "valid", "notice").is_err());
    assert_eq!(std::fs::read(path)?, b"truncated");
    Ok(())
}
