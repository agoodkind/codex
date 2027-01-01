use super::*;
use crate::tests::resolve;

#[test]
fn ag_public_list_requires_opt_in_and_excludes_non_text_models() {
    let body = br#"{"data":[{"id":"a/whisper-1"},{"id":"code"},{"id":"text-embedding-3"}]}"#;
    assert!(decode_provider_models(body, false, resolve).is_err());
    let models = decode_provider_models(body, true, resolve).unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].slug, "code");
    assert_eq!(models[0].display_name, "code");
    assert_eq!(models[0].priority, 0);
    assert!(!models[0].supports_reasoning_effort_updates);
    assert!(!models[0].use_responses_lite);
}
