//! [ag] Clears state from the previous provider when a chat changes providers.

use super::*;

impl ChatWidget {
    pub(crate) fn change_model_provider(&mut self, provider: &str) {
        if self.config.model_provider_id != provider {
            // A menu or reset request from the previous provider may no longer apply.
            self.clear_pending_rate_limit_reset_requests();
            if let Some(info) = self.config.model_providers.get(provider) {
                self.config.model_provider = info.clone();
            }
            self.config.model_provider_id = provider.to_owned();
            // A provider ID can also be a ChatGPT bucket ID.
            self.rate_limit_snapshots_by_limit_id.clear();
            self.provider_usage_unavailable_for = None;
            self.usage_notice_state.spend_notice = None;
            self.refresh_backend_banner_visibility();
            self.refresh_status_surfaces();
        }
        self.set_model_provider(provider);
    }
}
