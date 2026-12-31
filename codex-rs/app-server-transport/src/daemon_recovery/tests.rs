use super::*;

#[test]
fn ag_cutover_keeps_only_untransferred_threads() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("snapshot");
    let mut saved = RecoverySnapshot::default();
    for id in ["finished", "pending"] {
        saved.loaded.insert(id.into());
        saved.reviews.insert(
            id.into(),
            UpgradeContext {
                thread_id: id.into(),
                update_id: "update-1".into(),
                settings: serde_json::json!({}),
                operations: Vec::new(),
                children: vec![serde_json::json!({"interrupted": true})],
            },
        );
    }
    let bytes = serde_json::to_vec(&saved)?;
    let mut received: RecoverySnapshot = serde_json::from_slice(&bytes)?;
    assert_eq!(received, saved);
    received.retain_threads(&["pending".to_owned()].into());
    write_snapshot(&path, &received)?;
    let restored = read_snapshot(&path)?;
    assert_eq!(restored.loaded, ["pending".to_owned()].into());
    assert_eq!(restored.reviews.len(), 1);
    assert_eq!(restored.reviews["pending"].update_id, "update-1");
    Ok(())
}
