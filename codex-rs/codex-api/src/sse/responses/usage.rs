use codex_protocol::protocol::TokenUsage;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub(super) struct ResponseCompletedUsage {
    input_tokens: i64,
    input_tokens_details: Option<ResponseCompletedInputTokensDetails>,
    output_tokens: i64,
    output_tokens_details: Option<ResponseCompletedOutputTokensDetails>,
    total_tokens: i64,
    #[serde(default)]
    codex_rollout_budget_units: Option<serde_json::Number>,
}

impl From<ResponseCompletedUsage> for TokenUsage {
    fn from(val: ResponseCompletedUsage) -> Self {
        let input = val.input_tokens_details.unwrap_or_default();
        let reasoning = val
            .output_tokens_details
            .and_then(|details| details.reasoning_tokens);
        TokenUsage {
            by_model: None,
            reported_details: Some(codex_protocol::protocol::ReportedTokenDetails {
                cached: input.cached_tokens.is_some(),
                written: input.cache_write_tokens.is_some(),
                reasoning: reasoning.is_some(),
            }),
            input_tokens: val.input_tokens,
            cached_input_tokens: input.cached_tokens.unwrap_or_default(),
            cache_write_input_tokens: input.cache_write_tokens.unwrap_or_default(),
            output_tokens: val.output_tokens,
            reasoning_output_tokens: reasoning.unwrap_or_default(),
            total_tokens: val.total_tokens,
            codex_rollout_budget_units: val.codex_rollout_budget_units,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct ResponseCompletedInputTokensDetails {
    cached_tokens: Option<i64>,
    #[serde(default)]
    cache_write_tokens: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ResponseCompletedOutputTokensDetails {
    reasoning_tokens: Option<i64>,
}

#[cfg(test)]
mod tests;
