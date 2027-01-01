use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportedTokenDetails {
    pub cached: bool,
    pub written: bool,
    pub reasoning: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModelTokenUsage {
    pub provider: String,
    pub model: String,
    #[ts(type = "number")]
    pub input_tokens: i64,
    #[ts(type = "number | null")]
    pub cached_input_tokens: Option<i64>,
    #[ts(type = "number | null")]
    pub cache_write_input_tokens: Option<i64>,
    #[ts(type = "number")]
    pub output_tokens: i64,
    #[ts(type = "number | null")]
    pub reasoning_output_tokens: Option<i64>,
    #[ts(type = "number")]
    pub total_tokens: i64,
}

impl ModelTokenUsage {
    pub fn from_response(provider: String, model: String, usage: &TokenUsage) -> Self {
        let details = usage.reported_details;
        Self {
            provider,
            model,
            input_tokens: usage.input_tokens,
            cached_input_tokens: details
                .filter(|d| d.cached)
                .map(|_| usage.cached_input_tokens),
            cache_write_input_tokens: details
                .filter(|d| d.written)
                .map(|_| usage.cache_write_input_tokens),
            output_tokens: usage.output_tokens,
            reasoning_output_tokens: details
                .filter(|d| d.reasoning)
                .map(|_| usage.reasoning_output_tokens),
            total_tokens: usage.total_tokens,
        }
    }

    pub fn accumulate(self, rows: &mut Vec<Self>) {
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.provider == self.provider && r.model == self.model)
        {
            let sum = |a: Option<i64>, b: Option<i64>| a.zip(b).map(|(a, b)| a.saturating_add(b));
            row.input_tokens += self.input_tokens;
            row.output_tokens += self.output_tokens;
            row.total_tokens += self.total_tokens;
            row.cached_input_tokens = sum(row.cached_input_tokens, self.cached_input_tokens);
            row.cache_write_input_tokens =
                sum(row.cache_write_input_tokens, self.cache_write_input_tokens);
            row.reasoning_output_tokens =
                sum(row.reasoning_output_tokens, self.reasoning_output_tokens);
        } else {
            rows.push(self);
        }
    }
}
