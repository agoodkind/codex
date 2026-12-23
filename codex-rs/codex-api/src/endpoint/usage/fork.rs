//! [ag] Fork additions to `usage`.

use super::*;
use codex_protocol::protocol::RateLimitWindow;

/// [ag] Providers can report rolling limits without a monetary allowance.
#[derive(Debug, PartialEq)]
pub enum CurrentUserUsage {
    Spend(CurrentUserSpend),
    Windows {
        primary: Option<RateLimitWindow>,
        secondary: Option<RateLimitWindow>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::endpoint) struct WindowResponse {
    pub(super) rate_limits: Windows,
}

#[derive(Deserialize)]
pub(in crate::endpoint) struct Windows {
    pub(super) primary: Option<UsageWindow>,
    pub(super) secondary: Option<UsageWindow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::endpoint) struct UsageWindow {
    pub(super) used_percent: i32,
    pub(super) window_duration_mins: i64,
    pub(super) resets_at: Option<i64>,
}

impl From<UsageWindow> for RateLimitWindow {
    fn from(window: UsageWindow) -> Self {
        Self {
            used_percent: f64::from(window.used_percent),
            window_minutes: Some(window.window_duration_mins),
            resets_at: window.resets_at,
        }
    }
}

pub(in crate::endpoint) fn decode_provider_usage(body: &[u8]) -> Option<CurrentUserUsage> {
    if let Ok(WindowResponse { rate_limits }) = serde_json::from_slice(body) {
        let Windows { primary, secondary } = rate_limits;
        if primary.is_none() && secondary.is_none() {
            return None;
        }
        for window in primary.iter().chain(&secondary) {
            if !(0..=100).contains(&window.used_percent)
                || window.window_duration_mins <= 0
                || window.resets_at.is_some_and(|reset| reset <= 0)
            {
                return None;
            }
        }
        return Some(CurrentUserUsage::Windows {
            primary: primary.map(Into::into),
            secondary: secondary.map(Into::into),
        });
    }
    decode_usage(body).map(CurrentUserUsage::Spend)
}
