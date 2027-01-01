use super::*;
use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn parses_cache_write_token_usage() {
    let usage: ResponseCompletedUsage = serde_json::from_value(json!({
        "input_tokens": 100,
        "input_tokens_details": {
            "cached_tokens": 40,
            "cache_write_tokens": 60
        },
        "output_tokens": 10,
        "output_tokens_details": { "reasoning_tokens": 5 },
        "total_tokens": 110,
        "codex_rollout_budget_units": 2.5
    }))
    .expect("valid response usage");

    assert_eq!(
        TokenUsage::from(usage),
        TokenUsage {
            input_tokens: 100,
            cached_input_tokens: 40,
            cache_write_input_tokens: 60,
            output_tokens: 10,
            reasoning_output_tokens: 5,
            total_tokens: 110,
            by_model: None,
            reported_details: Some(codex_protocol::protocol::ReportedTokenDetails {
                cached: true,
                written: true,
                reasoning: true,
            }),
            codex_rollout_budget_units: serde_json::Number::from_f64(2.5),
        }
    );
}
