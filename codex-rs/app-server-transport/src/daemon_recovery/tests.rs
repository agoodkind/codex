use super::*;

#[test]
fn ag_invalid_optional_review_does_not_block_turn_recovery() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("snapshot");
    let saved = serde_json::json!({
        "interrupted": {
            "pending": {"turn_id": "turn-1", "client_turn_id": "request-1", "upgrade": false},
            "foreign": {"turn_id": "turn-2"},
        },
        "reviews": {
            "bad": false,
            "good": {
                "update_id": "update-1",
                "thread_id": "good",
                "settings": {},
                "operations": [],
                "children": []
            }
        }
    });
    let records = [
        "pending".to_owned(),
        "bad".to_owned(),
        "good".to_owned(),
        format!("codex-interrupted-v1:{saved}"),
    ];
    std::fs::write(&path, serde_json::to_vec(&records)?)?;
    let restored = read_snapshot(&path)?;
    assert_eq!(restored.interrupted.len(), 1);
    assert_eq!(restored.interrupted["pending"].upgrade, None);
    assert_eq!(
        restored.interrupted["pending"].client_turn_id.as_deref(),
        Some("request-1")
    );
    assert_eq!(restored.reviews.len(), 1);
    assert_eq!(restored.reviews["good"].thread_id, "good");
    Ok(())
}

#[test]
fn ag_invalid_required_turn_rejects_snapshot() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("snapshot");
    for metadata in [
        r#"codex-interrupted-v1:{"interrupted":{"pending":{"turn_id":1}}}"#,
        r#"codex-interrupted-v2:{"interrupted":{}}"#,
    ] {
        let bytes = serde_json::to_vec(&["pending", metadata])?;
        std::fs::write(&path, &bytes)?;
        assert_eq!(
            read_snapshot(&path).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(std::fs::read(&path)?, bytes);
    }
    Ok(())
}

#[test]
fn ag_cutover_keeps_only_untransferred_threads() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("snapshot");
    let mut saved = RecoverySnapshot::default();
    for id in ["finished", "pending"] {
        saved.loaded.insert(id.into());
        let review = UpgradeContext {
            thread_id: id.into(),
            update_id: "update-1".into(),
            settings: serde_json::json!({}),
            operations: Vec::new(),
            children: vec![serde_json::json!({"interrupted": true})],
        };
        saved.reviews.insert(id.into(), review.clone());
        saved.interrupted.insert(
            id.into(),
            InterruptedTurn {
                turn_id: "turn-1".into(),
                client_turn_id: Some("request-1".into()),
                output_schema: None,
                service_tier: None,
                cyber_access_program: None,
                local_environment: None,
                upgrade: Some(review),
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
    assert_eq!(restored, received);
    Ok(())
}
