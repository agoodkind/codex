//! [ag] Apply the child account to a new or resumed thread.

use super::CodexErr;
use super::CodexResult;
use super::CodexThread;
use super::Config;
use super::StartThreadOptions;
use crate::agent::child_config::fork::select_account;
use codex_child_policy::account::resumed_model;
use codex_protocol::openai_models::ReasoningEffort;

/// Fresh children also inherit the parent model's base instructions.
pub(super) async fn mark_provider_change(options: &mut StartThreadOptions, parent: &CodexThread) {
    if parent.config_snapshot().await.model_provider_id != options.config.model_provider_id {
        options.thread_extension_init.insert(crate::ProviderChanged);
    }
}

pub(super) fn resume(
    config: &mut Config,
    provider: &str,
    model: Option<String>,
    effort: Option<ReasoningEffort>,
) -> CodexResult<()> {
    select_account(config, provider).map_err(CodexErr::InvalidRequest)?;
    if let Some((model, effort)) = resumed_model(model, effort) {
        config.model = Some(model);
        config.model_reasoning_effort = effort;
    }
    Ok(())
}
