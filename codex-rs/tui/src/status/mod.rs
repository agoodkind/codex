//! Status output formatting and display adapters for the TUI.
//!
//! This module turns protocol-level snapshots into stable display structures used by `/status`
//! output and footer/status-line helpers, while keeping rendering concerns out of transport-facing
//! code. The status summary is borderless and wraps values without truncating paths or IDs.
//!
//! `rate_limits` is the main integration point for status-line usage-limit items: it converts raw
//! window snapshots into local-time labels and classifies data as available, stale, or missing.
mod account;
mod card;
mod format;
mod helpers;
mod providers;
mod rate_limits;
pub(crate) mod remote_connection;
mod thread_usage;
// [ag] Load the Updates tab alongside the fork updater.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod updates;

pub(crate) use account::StatusAccountDisplay;
pub(crate) use card::StatusReport;
#[cfg(test)]
pub(crate) use card::new_status_output;
#[cfg(test)]
pub(crate) use card::new_status_output_with_rate_limits;
pub(crate) use format::StatusFieldId;
pub(crate) use format::StatusTab;
pub(crate) use helpers::compose_agents_summary;
pub(crate) use helpers::format_directory_display;
pub(crate) use helpers::format_reset_timestamp;
pub(crate) use helpers::format_tokens_compact;
pub(crate) use helpers::plan_type_display_name;
pub(crate) use providers::ProviderSection;
pub(crate) use providers::ProviderValue;
pub(crate) use providers::provider_limit_rows;
pub(crate) use rate_limits::RateLimitSnapshotDisplay;
pub(crate) use rate_limits::RateLimitWindowDisplay;
#[cfg(test)]
pub(crate) use rate_limits::rate_limit_snapshot_display;
pub(crate) use rate_limits::rate_limit_snapshot_display_for_limit;
pub(crate) use thread_usage::format_credit_micros;
pub(crate) use thread_usage::format_estimated_usd_micros;
pub(crate) use thread_usage::thread_cost_micros;

// [ag] Use matching colors for the session header and the Updates tab.
pub(crate) fn update_palette() -> codex_status_format::Palette {
    use crate::style::StatusTone;
    use crate::style::status_style;
    codex_status_format::Palette {
        attention: status_style(StatusTone::Attention),
        success: status_style(StatusTone::Success),
        failure: status_style(StatusTone::Failure),
        accent: crate::style::accent_color(),
    }
}

#[cfg(test)]
mod tests;
