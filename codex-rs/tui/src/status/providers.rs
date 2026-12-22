//! [ag] Group the active provider and other configured providers in /status.

use super::format::FieldFormatter;
use super::format::ReportRow;
use super::format::StatusField;
use super::format::StatusFieldId;
use super::format::StatusTab;
use super::rate_limits::RateLimitSnapshotDisplay;
use super::rate_limits::StatusRateLimitData;
use super::rate_limits::StatusRateLimitValue;
use super::rate_limits::compose_rate_limit_data_many;
use super::rate_limits::format_status_limit_summary;
use super::rate_limits::render_status_limit_progress_bar;
use chrono::Local;
use ratatui::prelude::*;
use std::collections::BTreeMap;

// [ag] Refresh and selection use the provider ID even when two accounts share a label.
#[derive(Debug)]
pub(crate) struct ProviderSection {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) active: bool,
    pub(crate) group_account: Option<(String, String)>,
    pub(crate) fields: Vec<(String, ProviderValue)>,
}

// [ag] Decide whether the bar fits when the terminal renders or resizes.
#[derive(Clone, Debug)]
pub(crate) struct ProviderValue {
    pub(crate) text: String,
    pub(crate) remaining: Option<f64>,
}

impl From<&str> for ProviderValue {
    fn from(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            remaining: None,
        }
    }
}

impl ProviderValue {
    fn display(&self, width: usize) -> String {
        if let Some(left) = self.remaining {
            let bar = render_status_limit_progress_bar(left);
            if bar.chars().count() + " 100% left".len() <= width {
                return format!("{bar} {}", self.text);
            }
        }
        self.text.clone()
    }
}

pub(crate) fn provider_limit_rows(
    snapshots: &[RateLimitSnapshotDisplay],
) -> Vec<(String, ProviderValue)> {
    let data = compose_rate_limit_data_many(snapshots, Local::now());
    let mut output = Vec::new();
    if let StatusRateLimitData::Available(rows) | StatusRateLimitData::Stale(rows) = &data {
        for row in rows {
            let value = match &row.value {
                StatusRateLimitValue::Text(text) => ProviderValue::from(text.as_str()),
                StatusRateLimitValue::Window {
                    percent_used,
                    less_than_one_percent_left,
                    resets_at,
                    details,
                } => {
                    let left = (100.0 - percent_used).clamp(0.0, 100.0);
                    let mut value = if *less_than_one_percent_left {
                        "<1% left".to_owned()
                    } else {
                        format_status_limit_summary(left)
                    };
                    if let Some(reset) = resets_at {
                        value.push_str(&format!(" (resets {reset})"));
                    }
                    if let Some(details) = details {
                        value.push(' ');
                        value.push_str(details);
                    }
                    ProviderValue {
                        text: value,
                        remaining: Some(left),
                    }
                }
            };
            output.push((row.label.clone(), value));
        }
    }
    if matches!(data, StatusRateLimitData::Stale(_)) {
        output.push(("Warning".into(), "Limits may be out of date.".into()));
    }
    output
}

pub(super) fn provider_rows(
    section: &ProviderSection,
    formatter: &FieldFormatter,
    account: Option<String>,
    value_width: usize,
) -> Vec<ReportRow> {
    let mut title = account.unwrap_or_else(|| section.name.clone());
    if section.active {
        title.push_str(" (active)");
    }
    let mut rows = vec![ReportRow {
        field: None,
        lines: vec![title.bold().into()],
    }];
    let mut counts = BTreeMap::new();
    for (label, value) in &section.fields {
        let occurrence = counts.entry(label).or_insert(0);
        *occurrence += 1;
        rows.push(ReportRow {
            field: (!value.text.is_empty()).then(|| StatusField {
                id: StatusFieldId::Provider(section.id.clone(), label.clone(), *occurrence),
                label: label.clone(),
                value: value.display(usize::MAX),
                url: None,
            }),
            lines: vec![Line::from(
                formatter.full_spans(label, vec![value.display(value_width).into()]),
            )],
        });
    }
    rows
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

pub(super) fn providers_tab(sections: &[ProviderSection], width: u16) -> StatusTab {
    let width = usize::from(width);
    if width == 0 {
        return StatusTab::default();
    }
    let labels = sections
        .iter()
        .flat_map(|section| section.fields.iter().map(|(label, _)| label));
    let flat = FieldFormatter::from_labels(labels.clone(), width / 3, "  ");
    let nested = FieldFormatter::from_labels(labels, width / 3, "    ");
    let mut counts = BTreeMap::new();
    for section in sections {
        if let Some(pair) = &section.group_account {
            *counts.entry(pair).or_insert(0) += 1;
        }
    }
    let mut tab = StatusTab::default();
    let mut previous_group = None;
    for section in display_order(sections) {
        let mut rows = Vec::new();
        let group = section.group_account.as_ref().map(|(group, _)| group);
        let new_group = group.is_none() || group != previous_group;
        if new_group && !tab.lines.is_empty() {
            rows.push(ReportRow::spacer());
        }
        previous_group = group;
        let (formatter, heading) = if let Some(pair @ (group, account)) = &section.group_account {
            if new_group {
                rows.push(ReportRow {
                    field: None,
                    lines: vec![group.clone().bold().into()],
                });
            }
            let title = if counts.get(pair).is_some_and(|count| *count > 1) {
                format!("  {account} ({})", section.id)
            } else {
                format!("  {account}")
            };
            (&nested, Some(title))
        } else {
            (&flat, None)
        };
        rows.extend(provider_rows(
            section,
            formatter,
            heading,
            formatter.value_width(width),
        ));
        let rendered = formatter.layout(rows, width, "  ");
        let start = tab.lines.len();
        tab.lines.extend(rendered.lines);
        tab.fields.extend(
            rendered
                .fields
                .into_iter()
                .map(|(range, field)| (start + range.start..start + range.end, field)),
        );
    }
    tab
}
