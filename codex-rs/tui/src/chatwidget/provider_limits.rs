//! [ag] Keep response limits local to the conversation and the model that made the request.

use super::*;
use crate::app_event::RateLimitReadError;
use crate::status::ProviderSection;
use crate::status::ProviderValue;
use crate::status::provider_limit_rows;
use codex_app_server_protocol::GetAccountRateLimitsResponse;
use codex_config::config_toml::is_reserved_model_provider_id;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use codex_protocol::num_format::format_with_separators;
use codex_protocol::protocol::ProviderLimit;
use codex_protocol::protocol::ProviderRateLimits;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct ProviderLimits {
    readings: BTreeMap<(String, String), ProviderRateLimits>,
    refresh: Option<Uuid>,
    active_refresh_failed: bool,
    sections: BTreeMap<String, Vec<(String, ProviderValue)>>,
    next_update: Option<i64>,
}

fn fresh(limit: &ProviderLimit, now: i64) -> bool {
    limit.resets_at_ms.is_none_or(|reset| reset > now)
}

fn percent(limit: &ProviderLimit) -> Option<f64> {
    let maximum = limit.limit.filter(|value| *value > 0)?;
    let remaining = limit.remaining.filter(|value| *value <= maximum)?;
    Some(100.0 * remaining as f64 / maximum as f64)
}

fn percentage(value: f64) -> String {
    if value > 0.0 && value < 1.0 {
        "<1%".into()
    } else {
        format!("{value:.0}%")
    }
}

fn reset_text(reset: i64, now: i64) -> String {
    let seconds = reset.saturating_sub(now).saturating_add(999) / 1000;
    let mut parts = Vec::new();
    for (count, unit) in [
        (seconds / 3600, "hour"),
        (seconds % 3600 / 60, "minute"),
        (seconds % 60, "second"),
    ] {
        if count > 0 {
            let suffix = if count == 1 { "" } else { "s" };
            parts.push(format!("{count} {unit}{suffix}"));
        }
    }
    format!("Resets in {}", parts.join(" "))
}

fn limits(reading: &ProviderRateLimits) -> impl Iterator<Item = (&'static str, &ProviderLimit)> {
    [
        ("Request limit", reading.requests.as_ref()),
        ("Text limit", reading.tokens.as_ref()),
        ("Project text limit", reading.project_tokens.as_ref()),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
}

fn warning_level(limit: &ProviderLimit, now: i64) -> u8 {
    if !fresh(limit, now) {
        0
    } else if limit.remaining == Some(0) {
        2
    } else if percent(limit).is_some_and(|value| value <= 25.0) {
        1
    } else {
        0
    }
}

fn warning(provider: &str, name: &str, limit: &ProviderLimit, now: i64) -> String {
    let amount = if limit.remaining == Some(0) {
        "exhausted".into()
    } else {
        format!("{} left", percentage(percent(limit).unwrap_or_default()))
    };
    let reset = limit
        .resets_at_ms
        .map(|at| format!(". {}", reset_text(at, now)))
        .unwrap_or_default();
    format!("{provider} · {name} {amount}{reset}")
}

fn count(value: u64) -> String {
    i64::try_from(value)
        .map(format_with_separators)
        .unwrap_or_else(|_| value.to_string())
}

fn limit_rows(reading: &ProviderRateLimits, now: i64, rows: &mut Vec<(String, ProviderValue)>) {
    rows.push(("Model".into(), reading.model.as_str().into()));
    for (name, limit) in limits(reading) {
        if !fresh(limit, now) {
            rows.push((name.into(), "Expired".into()));
            continue;
        }
        let unit = if name == "Request limit" {
            "requests"
        } else {
            "tokens"
        };
        let mut parts = Vec::new();
        let remaining = percent(limit);
        if let Some(value) = remaining {
            parts.push(format!("{} left", percentage(value)));
        }
        match (limit.remaining, limit.limit) {
            (Some(left), Some(total)) => {
                parts.push(format!("{} of {} {unit} left", count(left), count(total)))
            }
            (Some(left), None) => parts.push(format!("{} {unit} left", count(left))),
            (None, Some(total)) => parts.push(format!("{} {unit}", count(total))),
            (None, None) => {}
        }
        if let Some(at) = limit.resets_at_ms {
            parts.push(reset_text(at, now));
        }
        rows.push((
            name.into(),
            ProviderValue {
                text: parts.join(" · "),
                remaining,
            },
        ));
    }
}

impl ChatWidget {
    pub(crate) fn uses_provider_limits(&self) -> bool {
        self.quota_provider_id() != OPENAI_PROVIDER_ID
            && self.thread_params_mode != crate::ThreadParamsMode::Cloud
    }

    fn active_reading(&self) -> Option<&ProviderRateLimits> {
        self.fork.provider_limits.readings.get(&(
            self.quota_provider_id().to_owned(),
            self.current_model().to_owned(),
        ))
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
        let (name, value) = limits(self.active_reading()?)
            .filter(|(name, limit)| (*name == "Request limit") == requests && fresh(limit, now))
            .filter_map(|(name, limit)| Some((name, percent(limit)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))?;
        Some(format!("{name} {} left", percentage(value)))
    }

    pub(super) fn provider_notice(&self, width: u16) -> Option<ratatui::text::Line<'static>> {
        let now = Local::now().timestamp_millis();
        let (name, limit) = limits(self.active_reading()?)
            .filter(|(_, limit)| warning_level(limit, now) > 0)
            .min_by(|(_, a), (_, b)| {
                percent(a)
                    .unwrap_or_default()
                    .total_cmp(&percent(b).unwrap_or_default())
            })?;
        let message = warning(
            self.provider_name(self.quota_provider_id()),
            name,
            limit,
            now,
        );
        let compact = message
            .split_once(". Resets")
            .map_or(message.as_str(), |(label, _)| label);
        let line = crate::footer_hint::first_fitting_line(
            [
                ratatui::text::Line::from(format!("⚠ {message}")),
                ratatui::text::Line::from(format!("⚠ {compact}")),
            ],
            width,
        );
        (!line.spans.is_empty()).then_some(line.style(crate::style::warning_notice_style()))
    }

    pub(super) fn receive_provider_limits(&mut self, reading: ProviderRateLimits) {
        let key = (reading.provider.clone(), reading.model.clone());
        let previous = self.fork.provider_limits.readings.get(&key);
        if previous.is_some_and(|old| old.observed_at_ms > reading.observed_at_ms) {
            return;
        }
        let now = Local::now().timestamp_millis();
        let mut warnings = Vec::new();
        if self.uses_provider_limits()
            && self.quota_provider_id() == reading.provider
            && self.current_model() == reading.model
        {
            for (name, limit) in limits(&reading) {
                let old_level = previous
                    .and_then(|old| limits(old).find(|(label, _)| *label == name))
                    .map_or(0, |(_, old)| warning_level(old, now));
                if warning_level(limit, now) > old_level {
                    warnings.push(warning(
                        self.provider_name(&reading.provider),
                        name,
                        limit,
                        now,
                    ));
                }
            }
        }
        self.fork.provider_limits.readings.insert(key, reading);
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
        let mut ids = self
            .config
            .model_providers
            .keys()
            .filter(|id| {
                id.as_str() == OPENAI_PROVIDER_ID
                    || !is_reserved_model_provider_id(id)
                    || configured.is_some_and(|table| table.get(id.as_str()).is_some())
                    || self.config.model_providers[*id].usage_url.is_some()
            })
            .cloned()
            .collect::<Vec<_>>();
        if !ids.iter().any(|id| id == active) {
            ids.push(active.to_owned());
        }
        ids.sort_by_key(|id| (id != active, id.clone()));
        ids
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
        if self.fork.provider_limits.refresh != Some(request_id)
            || self.active_status.upgrade().is_none()
        {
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
            Err(_) if id == OPENAI_PROVIDER_ID && !self.has_chatgpt_account => Vec::new(),
            Err(_) => vec![("Usage".into(), "Could not refresh".into())],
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
        let next = self
            .fork
            .provider_limits
            .readings
            .values()
            .flat_map(limits)
            .filter_map(|(_, limit)| limit.resets_at_ms)
            .filter(|at| *at > now)
            .min();
        self.fork.provider_limits.next_update = next.map(|at| {
            if report.is_some() {
                at.min(now + 1000)
            } else {
                at
            }
        });
        if let Some(at) = self.fork.provider_limits.next_update {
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
            let mut rows = Vec::new();
            for reading in self
                .fork
                .provider_limits
                .readings
                .values()
                .filter(|reading| reading.provider == id)
            {
                limit_rows(reading, now, &mut rows);
            }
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
