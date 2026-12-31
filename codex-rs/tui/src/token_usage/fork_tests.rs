use super::*;

#[test]
fn ag_usage_aggregates_cached_inputs_by_provider_and_task() {
    use codex_protocol::protocol::ModelTokenUsage;

    let background = BackgroundUsage::default();
    let first = ModelTokenUsage {
        provider: "work".into(),
        model: "same".into(),
        input_tokens: 100,
        cached_input_tokens: Some(80),
        cache_write_input_tokens: None,
        output_tokens: 20,
        reasoning_output_tokens: Some(7),
        total_tokens: 120,
    };
    let second = ModelTokenUsage {
        input_tokens: 300,
        cached_input_tokens: Some(0),
        total_tokens: 320,
        ..first.clone()
    };
    background.record("Suggestions", first.clone());
    background.record("Suggestions", second);
    background.record("Titles", first.clone());
    let rows = background.rows(&[ModelTokenUsage {
        provider: "personal".into(),
        ..first
    }]);
    assert_eq!(rows[0], ("Chat", "personal · same".into()));
    assert_eq!(rows[4], ("Suggestions", "work · same".into()));
    assert_eq!(rows[5].1, "400 input · 40 output · 440 total");
    assert_eq!(rows[6].1, "80 read · unknown written · 20.0% hit");
    assert_eq!(rows[7].1, "14");
    assert_eq!(rows[8].0, "Titles");
    assert_eq!(rows[10].1, "80 read · unknown written · 80.0% hit");
}
