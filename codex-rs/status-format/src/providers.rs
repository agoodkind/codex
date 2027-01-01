//! [ag] Track usage readings and format account limits.
use codex_protocol::num_format::format_with_separators;
use codex_protocol::protocol::ProviderLimit;
use codex_protocol::protocol::ProviderRateLimits;
use std::collections::BTreeMap;

// [ag] Refresh and selection use the provider ID even when two accounts share a label.
#[derive(Debug)]
pub struct ProviderSection {
    pub id: String,
    pub name: String,
    pub active: bool,
    pub group_account: Option<(String, String)>,
    pub fields: Vec<(String, ProviderValue)>,
}

// [ag] Decide whether the bar fits when the terminal renders or resizes.
#[derive(Clone, Debug)]
pub struct ProviderValue {
    pub text: String,
    pub remaining: Option<f64>,
}

impl From<&str> for ProviderValue {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            remaining: None,
        }
    }
}

#[derive(Default)]
pub struct Readings {
    values: BTreeMap<(String, String), ProviderRateLimits>,
    pub next_update: Option<i64>,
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

impl Readings {
    pub fn get(&self, provider: &str, model: &str) -> Option<&ProviderRateLimits> {
        self.values.get(&(provider.to_owned(), model.to_owned()))
    }

    pub fn record(
        &mut self,
        reading: ProviderRateLimits,
        active_name: Option<&str>,
        now: i64,
    ) -> Option<Vec<String>> {
        let key = (reading.provider.clone(), reading.model.clone());
        let previous = self.values.get(&key);
        if previous.is_some_and(|old| old.observed_at_ms > reading.observed_at_ms) {
            return None;
        }
        let mut warnings = Vec::new();
        if let Some(provider) = active_name {
            for (name, limit) in limits(&reading) {
                let old_level = previous
                    .and_then(|old| limits(old).find(|(label, _)| *label == name))
                    .map_or(0, |(_, old)| warning_level(old, now));
                if warning_level(limit, now) > old_level {
                    warnings.push(warning(provider, name, limit, now));
                }
            }
        }
        self.values.insert(key, reading);
        Some(warnings)
    }

    pub fn schedule(&mut self, now: i64, visible: bool) -> Option<i64> {
        let next = self
            .values
            .values()
            .flat_map(limits)
            .filter_map(|(_, limit)| limit.resets_at_ms)
            .filter(|at| *at > now)
            .min();
        self.next_update = next.map(|at| if visible { at.min(now + 1000) } else { at });
        self.next_update
    }

    pub fn rows(&self, id: &str, now: i64) -> Vec<(String, ProviderValue)> {
        let mut rows = Vec::new();
        for reading in self
            .values
            .values()
            .filter(|reading| reading.provider == id)
        {
            limit_rows(reading, now, &mut rows);
        }
        rows
    }
}

pub fn status_line(reading: &ProviderRateLimits, requests: bool, now: i64) -> Option<String> {
    let (name, value) = limits(reading)
        .filter(|(name, limit)| (*name == "Request limit") == requests && fresh(limit, now))
        .filter_map(|(name, limit)| Some((name, percent(limit)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(format!("{name} {} left", percentage(value)))
}

pub fn notice(reading: &ProviderRateLimits, provider: &str, now: i64) -> Option<[String; 2]> {
    let (name, limit) = limits(reading)
        .filter(|(_, limit)| warning_level(limit, now) > 0)
        .min_by(|(_, a), (_, b)| {
            percent(a)
                .unwrap_or_default()
                .total_cmp(&percent(b).unwrap_or_default())
        })?;
    let message = warning(provider, name, limit, now);
    let compact = message
        .split_once(". Resets")
        .map_or(message.as_str(), |(label, _)| label);

    Some([format!("⚠ {message}"), format!("⚠ {compact}")])
}

// [ag] Sort a separate view so Overview still sees the active provider and its full name.
fn display_order(sections: &[ProviderSection]) -> Vec<&ProviderSection> {
    let mut ordered: Vec<_> = sections.iter().collect();
    if sections
        .iter()
        .all(|section| section.group_account.is_none())
    {
        return ordered;
    }
    let active_group = sections
        .iter()
        .find(|section| section.active)
        .and_then(|section| section.group_account.as_ref())
        .map(|(group, _)| group);
    ordered.sort_by_key(|&section| {
        let group_key = match &section.group_account {
            Some((group, _)) => (Some(group) != active_group, group, None),
            None => (!section.active, &section.name, Some(&section.id)),
        };
        let account = section.group_account.as_ref().map(|(_, account)| account);
        (group_key, !section.active, account, &section.id)
    });
    ordered
}

pub struct Group<'a> {
    pub section: &'a ProviderSection,
    pub start: bool,
    pub label: Option<&'a str>,
    pub title: Option<String>,
}

pub fn groups(sections: &[ProviderSection]) -> Vec<Group<'_>> {
    let mut counts = BTreeMap::new();
    for section in sections {
        if let Some(pair) = &section.group_account {
            *counts.entry(pair).or_insert(0) += 1;
        }
    }

    let mut previous_group = None;
    let mut groups = Vec::with_capacity(sections.len());
    for section in display_order(sections) {
        let group = section
            .group_account
            .as_ref()
            .map(|(group, _)| group.as_str());
        let start = group.is_none() || group != previous_group;
        previous_group = group;
        let title = section.group_account.as_ref().map(|pair @ (_, account)| {
            if counts.get(pair).is_some_and(|count| *count > 1) {
                format!("  {account} ({})", section.id)
            } else {
                format!("  {account}")
            }
        });
        groups.push(Group {
            section,
            start,
            label: group.filter(|_| start),
            title,
        });
    }
    groups
}

pub fn status_provider_ids<'a>(
    active: &str,
    providers: impl IntoIterator<Item = (&'a str, bool)>,
) -> Vec<String> {
    let mut ids = providers
        .into_iter()
        .filter_map(|(id, visible)| visible.then(|| id.to_owned()))
        .collect::<Vec<_>>();
    if !ids.iter().any(|id| id == active) {
        ids.push(active.to_owned());
    }
    ids.sort_by_key(|id| (id != active, id.clone()));
    ids
}

pub fn accepts_refresh<Request: Eq>(
    active_request: Option<Request>,
    request: Request,
    panel_open: bool,
) -> bool {
    active_request == Some(request) && panel_open
}

pub enum RefreshFailure {
    Unavailable,
    Failed,
}

pub fn refresh_failure(openai: bool, chatgpt_account: bool) -> RefreshFailure {
    if openai && !chatgpt_account {
        RefreshFailure::Unavailable
    } else {
        RefreshFailure::Failed
    }
}
