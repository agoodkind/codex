use super::*;
use codex_protocol::protocol::ReportedTokenDetails;

#[test]
fn ag_temporary_helpers_keep_context_without_counting_the_parent_model() {
    let usage = TokenUsage {
        input_tokens: 12,
        output_tokens: 5,
        total_tokens: 17,
        reported_details: Some(ReportedTokenDetails {
            cached: true,
            written: false,
            reasoning: false,
        }),
        ..Default::default()
    };
    let mut attributed = response_usage(&usage, "provider", "original");
    let rows = attributed.by_model.as_ref().unwrap();
    assert_eq!(rows[0].model, "original");
    assert_eq!(rows[0].provider, "provider");
    assert_eq!(rows[0].cached_input_tokens, Some(0));
    assert_eq!(rows[0].reasoning_output_tokens, None);

    attributed.reported_details = None;
    assert_eq!(response_usage(&attributed, "other", "new"), attributed);
    let info = TokenUsageInfo {
        total_token_usage: attributed.clone(),
        last_token_usage: attributed,
        last_usage_includes_reasoning: None,
        model_context_window: Some(100),
    };
    assert_eq!(fork_usage(info.clone(), false), info);
    let helper = fork_usage(info.clone(), true);
    assert_eq!(helper.total_token_usage.by_model, None);
    assert_eq!(helper.total_token_usage.total_tokens, 17);
    assert_eq!(helper.last_token_usage, info.last_token_usage);
}
