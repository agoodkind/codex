use super::*;

/// [ag] A provider can report any subset of the standard rate limit headers.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLimit {
    #[ts(type = "number | null")]
    pub limit: Option<u64>,
    #[ts(type = "number | null")]
    pub remaining: Option<u64>,
    #[ts(type = "number | null")]
    pub resets_at_ms: Option<i64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRateLimits {
    pub provider: String,
    pub model: String,
    #[ts(type = "number")]
    pub observed_at_ms: i64,
    pub requests: Option<ProviderLimit>,
    pub tokens: Option<ProviderLimit>,
    pub project_tokens: Option<ProviderLimit>,
}
