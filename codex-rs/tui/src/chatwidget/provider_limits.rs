//! [ag] Keep response limits local to the conversation and the model that made the request.

use super::*;
use crate::app_event::RateLimitReadError;
use crate::status::ProviderSection;
use crate::status::ProviderValue;
use crate::status::provider_limit_rows;
use codex_app_server_protocol::GetAccountRateLimitsResponse;
use codex_config::config_toml::is_reserved_model_provider_id;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use codex_protocol::protocol::ProviderRateLimits;
use codex_status_format::providers;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct ProviderLimits {
    readings: providers::Readings,
    refresh: Option<Uuid>,
    active_refresh_failed: bool,
    sections: BTreeMap<String, Vec<(String, ProviderValue)>>,
}

impl ChatWidget {
    pub(crate) fn uses_provider_limits(&self) -> bool {
        self.quota_provider_id() != OPENAI_PROVIDER_ID
            && self.thread_params_mode != crate::ThreadParamsMode::Cloud
    }

    fn active_reading(&self) -> Option<&ProviderRateLimits> {
        self.fork
            .provider_limits
            .readings
            .get(self.quota_provider_id(), self.current_model())
    }

    fn provider_weekly_window(&self) -> Option<&RateLimitWindowDisplay> {
        let snapshot = self
            .rate_limit_snapshots_by_limit_id
            .get(self.quota_provider_id())
            .filter(|snapshot| snapshot.provider_windows)?;
        snapshot
            .primary
            .iter()
            .chain(&snapshot.secondary)
            .find(|window| {
                window
                    .window_minutes
                    .and_then(rate_limits::get_limits_duration)
                    .as_deref()
                    == Some("weekly")
            })
    }

    pub(super) fn provider_status_line(&self, requests: bool) -> Option<String> {
        if !requests && let Some(window) = self.provider_weekly_window() {
            return self.status_line_limit_display(Some(window), "weekly");
        }
        let now = Local::now().timestamp_millis();
        providers::status_line(self.active_reading()?, requests, now)
    }

    pub(super) fn provider_notice(&self, width: u16) -> Option<ratatui::text::Line<'static>> {
        let now = Local::now().timestamp_millis();
        let notices = providers::notice(
            self.active_reading()?,
            self.provider_name(self.quota_provider_id()),
            now,
        )?;
        let line =
            crate::footer_hint::first_fitting_line(notices.map(ratatui::text::Line::from), width);
        (!line.spans.is_empty()).then_some(line.style(crate::style::warning_notice_style()))
    }

    pub(super) fn receive_provider_limits(&mut self, reading: ProviderRateLimits) {
        let active_name = (self.uses_provider_limits()
            && self.quota_provider_id() == reading.provider
            && self.current_model() == reading.model)
            .then(|| self.provider_name(&reading.provider).to_owned());
        let Some(warnings) = self.fork.provider_limits.readings.record(
            reading,
            active_name.as_deref(),
            Local::now().timestamp_millis(),
        ) else {
            return;
        };
        for message in warnings {
            self.add_to_history(crate::history_cell::new_visible_warning_event(message));
        }
        self.refresh_status_surfaces();
        self.update_provider_sections();
        self.request_redraw();
    }

    pub(super) fn tick_provider_limits(&mut self) {
        for reading in self.fork.background_usage.take_limits() {
            self.receive_provider_limits(reading);
        }
        if self
            .fork
            .provider_limits
            .readings
            .next_update
            .is_some_and(|at| at <= Local::now().timestamp_millis())
        {
            self.refresh_status_surfaces();
            self.update_provider_sections();
        }
    }

    fn provider_name<'a>(&'a self, id: &'a str) -> &'a str {
        if id == OPENAI_PROVIDER_ID
            && (self.has_chatgpt_account
                || self
                    .fork
                    .provider_limits
                    .sections
                    .get(id)
                    .is_some_and(|rows| !rows.is_empty()))
        {
            return "ChatGPT";
        }
        self.config
            .model_providers
            .get(id)
            .map_or(id, |info| info.name.as_str())
    }

    fn status_provider_ids(&self) -> Vec<String> {
        let active = self.quota_provider_id();
        let effective = self.config.config_layer_stack.effective_config();
        let configured = effective.get("model_providers");
        providers::status_provider_ids(
            active,
            self.config.model_providers.iter().map(|(id, provider)| {
                let visible = id.as_str() == OPENAI_PROVIDER_ID
                    || !is_reserved_model_provider_id(id)
                    || configured.is_some_and(|table| table.get(id.as_str()).is_some())
                    || provider.usage_url.is_some();
                (id.as_str(), visible)
            }),
        )
    }

    pub(super) fn start_provider_status(&mut self) {
        let request_id = Uuid::new_v4();
        self.fork.provider_limits.refresh = Some(request_id);
        self.fork.provider_limits.active_refresh_failed = false;
        self.fork.provider_limits.sections.clear();
        for id in self.status_provider_ids() {
            if id == self.quota_provider_id() && self.rate_limit_source().is_some() {
                continue;
            }
            if (id == OPENAI_PROVIDER_ID && self.uses_provider_limits())
                || self
                    .config
                    .model_providers
                    .get(&id)
                    .is_some_and(|info| info.usage_url.is_some())
            {
                self.fork
                    .provider_limits
                    .sections
                    .insert(id.clone(), vec![("Limits".into(), "Refreshing…".into())]);
                self.app_event_tx.send(AppEvent::ReadProviderUsage {
                    request_id,
                    provider_id: id,
                });
            }
        }
        self.update_provider_sections();
    }

    pub(crate) fn finish_provider_status(
        &mut self,
        request_id: Uuid,
        id: String,
        result: Result<GetAccountRateLimitsResponse, RateLimitReadError>,
    ) {
        if !providers::accepts_refresh(
            self.fork.provider_limits.refresh,
            request_id,
            self.active_status.upgrade().is_some(),
        ) {
            return;
        }
        let rows = match result {
            Ok(response) => {
                let snapshots = if id == OPENAI_PROVIDER_ID {
                    crate::app_server_session::app_server_rate_limit_snapshots(response)
                } else {
                    vec![response.rate_limits]
                };
                let snapshots = snapshots
                    .iter()
                    .map(|snapshot| {
                        let name = snapshot
                            .limit_name
                            .clone()
                            .or_else(|| snapshot.limit_id.clone())
                            .unwrap_or_else(|| "codex".into());
                        let mut display = rate_limit_snapshot_display_for_limit(
                            snapshot,
                            name,
                            Local::now(),
                            self.clock_format,
                        );
                        display.provider_windows =
                            id != OPENAI_PROVIDER_ID && display.individual_limit.is_none();
                        display
                    })
                    .collect::<Vec<_>>();
                provider_limit_rows(&snapshots)
            }
            Err(_) => {
                match providers::refresh_failure(id == OPENAI_PROVIDER_ID, self.has_chatgpt_account)
                {
                    providers::RefreshFailure::Unavailable => Vec::new(),
                    providers::RefreshFailure::Failed => {
                        vec![("Usage".into(), "Could not refresh".into())]
                    }
                }
            }
        };
        self.fork.provider_limits.sections.insert(id, rows);
        self.update_provider_sections();
        self.request_redraw();
    }

    pub(crate) fn provider_refresh_failed(&mut self, request_id: Uuid) {
        if self
            .pending_status_quota
            .get(&request_id)
            .is_some_and(|panel| panel.ptr_eq(&self.active_status))
        {
            self.fork.provider_limits.active_refresh_failed = true;
        }
    }

    pub(super) fn update_provider_sections(&mut self) {
        let now = Local::now().timestamp_millis();
        let report = self.active_status.upgrade();
        if let Some(at) = self
            .fork
            .provider_limits
            .readings
            .schedule(now, report.is_some())
        {
            self.frame_requester
                .schedule_frame_in(std::time::Duration::from_millis((at - now) as u64));
        }
        let Some(report) = report else {
            return;
        };
        let ids = self.status_provider_ids();
        if ids.len() == 1 && !self.uses_provider_limits() {
            report.set_provider_sections(Vec::new(), /*active_is_third_party*/ false);
            return;
        }
        let mut sections = Vec::new();
        for id in ids {
            let active = id == self.quota_provider_id();
            let group_account = self
                .config
                .model_providers
                .get(&id)
                .and_then(|info| info.account_group())
                .map(|(group, account)| (group.to_owned(), account.to_owned()));
            let mut rows = self.fork.provider_limits.readings.rows(&id, now);
            if active && !self.fork.provider_limits.sections.contains_key(&id) {
                let snapshots = self
                    .rate_limit_snapshots_by_limit_id
                    .values()
                    .filter(|s| {
                        if self.uses_provider_limits() {
                            (s.limit_id == id
                                && (s.individual_limit.is_some() || s.provider_windows))
                                || (self.status_account_display
                                    == Some(StatusAccountDisplay::ApiKey)
                                    && self.quota_source() == Some(RateLimitSource::Account))
                        } else {
                            true
                        }
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                rows.extend(provider_limit_rows(&snapshots));
                if self.fork.provider_limits.active_refresh_failed && self.uses_provider_limits() {
                    rows.push(("Usage".into(), "Could not refresh".into()));
                }
            } else if let Some(extra) = self.fork.provider_limits.sections.get(&id) {
                rows.extend(extra.iter().cloned());
            }
            let usage = self
                .fork
                .background_usage
                .provider_rows(&self.fork.provider_usage, Some(&id));
            // [ag] A built-in provider can exist without a configured account.
            if !active
                && id == OPENAI_PROVIDER_ID
                && !self.has_chatgpt_account
                && rows.is_empty()
                && usage.is_empty()
            {
                continue;
            }
            if rows.is_empty() {
                let missing = if active
                    && matches!(
                        self.rate_limit_source(),
                        Some(RateLimitSource::Provider { .. })
                    ) {
                    "data not available yet"
                } else {
                    "Not reported"
                };
                rows.push(("Limits".into(), missing.into()));
            }
            rows.extend(usage.into_iter().map(|(key, text)| {
                (
                    key.to_string(),
                    ProviderValue {
                        text,
                        remaining: None,
                    },
                )
            }));
            sections.push(ProviderSection {
                name: self.provider_name(&id).to_owned(),
                id,
                active,
                group_account,
                fields: rows,
            });
        }
        report.set_provider_sections(sections, self.uses_provider_limits());
    }
}
