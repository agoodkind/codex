use super::*;

#[test]
fn ag_explicit_reasoning_inherits_provider_without_replacing_model_or_effort() {
    let mut overrides = Some(HashMap::from([(
        "model_reasoning_effort".to_owned(),
        Value::String("low".to_owned()),
    )]));
    let mut model = None;
    let mut provider = None;
    restore(
        &mut overrides,
        &mut model,
        &mut provider,
        Some("saved"),
        "saved-provider",
        Some("high".to_owned()),
    );
    assert_eq!(model, None);
    assert_eq!(provider.as_deref(), Some("saved-provider"));
    assert_eq!(
        overrides.and_then(|values| values.get("model_reasoning_effort").cloned()),
        Some(Value::String("low".to_owned()))
    );
}
