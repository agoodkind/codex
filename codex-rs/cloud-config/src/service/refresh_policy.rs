//! [ag] Select retry timing and publication for cloud configuration snapshots.

use codex_config::CloudConfigBundle;
use codex_config::CloudConfigBundleLoadError;
use codex_config::CloudConfigBundleLoadErrorCode;
use std::time::Duration;

pub(super) const CLOUD_CONFIG_BUNDLE_MAX_ATTEMPTS: usize = 5;
pub(super) const CLOUD_CONFIG_BUNDLE_CACHE_REFRESH_INTERVAL: Duration =
    Duration::from_secs(15 * 60);
pub(super) const CLOUD_CONFIG_BUNDLE_TIMEOUT_RETRY_INTERVAL: Duration = Duration::from_secs(5);
pub(super) const CLOUD_CONFIG_BUNDLE_LOAD_FAILED_MESSAGE: &str =
    "Failed to load cloud config bundle (workspace-managed policies).";
pub(super) fn optional_bundle(bundle: CloudConfigBundle) -> Option<CloudConfigBundle> {
    if bundle.is_empty() {
        None
    } else {
        Some(bundle)
    }
}

pub(super) enum CachedBundleLookup {
    Hit(Option<CloudConfigBundle>),
    Miss,
}

pub(super) fn refresh_interval(
    bundle: Option<&Result<Option<CloudConfigBundle>, CloudConfigBundleLoadError>>,
) -> Duration {
    if matches!(bundle, Some(Err(error)) if error.code() == CloudConfigBundleLoadErrorCode::Timeout)
    {
        CLOUD_CONFIG_BUNDLE_TIMEOUT_RETRY_INTERVAL
    } else {
        CLOUD_CONFIG_BUNDLE_CACHE_REFRESH_INTERVAL
    }
}

pub(super) enum RefreshPublication {
    Replace,
    RecordFailure,
    Keep,
}

pub(super) fn publication(next_ok: bool, current_ok: bool) -> RefreshPublication {
    match (next_ok, current_ok) {
        (true, _) => RefreshPublication::Replace,
        (false, false) => RefreshPublication::RecordFailure,
        (false, true) => RefreshPublication::Keep,
    }
}
