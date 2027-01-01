use super::*;

/// Only a provider response with reported details starts a new per-model row.
pub fn response_usage(usage: &TokenUsage, provider: &str, model: &str) -> TokenUsage {
    let mut attributed = usage.clone();
    if usage.reported_details.is_some() {
        attributed.by_model = Some(vec![ModelTokenUsage::from_response(
            provider.to_owned(),
            model.to_owned(),
            usage,
        )]);
    }
    attributed
}

/// Temporary helpers inherit the context count but report only their own model usage.
pub fn fork_usage(mut info: TokenUsageInfo, ephemeral: bool) -> TokenUsageInfo {
    if ephemeral {
        info.total_token_usage.by_model = None;
    }
    info
}

#[cfg(test)]
mod tests;
