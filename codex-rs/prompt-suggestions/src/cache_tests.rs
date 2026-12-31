use super::TurnSuggestion;
use std::io;
use std::path::Path;

#[test]
fn ag_saved_suggestions_keep_their_format_and_reject_invalid_text() -> io::Result<()> {
    let path = Path::new("chat.json");
    let previous = br#"{"turn_id":"first","result":{"Ready":"continue"}}"#;
    let restored = TurnSuggestion::decode(path, previous)?;
    assert_eq!(restored.path(), Some(path));
    assert_eq!(serde_json::to_vec(&restored)?, previous);
    let invalid = br#"{"turn_id":"first","result":{"Ready":"one\ntwo"}}"#;
    assert!(matches!(
        TurnSuggestion::decode(path, invalid),
        Err(error) if error.kind() == io::ErrorKind::InvalidData
    ));
    Ok(())
}
