use super::*;

#[test]
fn ag_store_checkpoint_rejects_unknown_versions_and_exhausted_generations() -> Result<(), String> {
    let checkpoint = serde_json::to_vec(&(CHECKPOINT_VERSION, 7, vec![vec![("name", "42")]]))
        .map_err(|error| error.to_string())?;
    let (next, batches) = decode(&checkpoint)?;
    assert_eq!(next, 8);
    assert_eq!(batches[0][0], ("name".to_owned(), "42".to_owned()));
    assert!(decode(b"[1,7,[]]").is_err());
    let exhausted = format!("[{CHECKPOINT_VERSION},{},[]]", u64::MAX);
    assert!(decode(exhausted.as_bytes()).is_err());
    Ok(())
}
