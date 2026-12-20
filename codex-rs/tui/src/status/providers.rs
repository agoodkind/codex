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

pub(super) type ProviderSection = (String, Vec<(String, String)>);

pub(crate) fn provider_limit_rows(snapshots: &[RateLimitSnapshotDisplay]) -> Vec<(String, String)> {
    let data = compose_rate_limit_data_many(snapshots, Local::now());
    let mut output = Vec::new();
    if let StatusRateLimitData::Available(rows) | StatusRateLimitData::Stale(rows) = &data {
        for row in rows {
            let value = match &row.value {
                StatusRateLimitValue::Text(text) => text.clone(),
                StatusRateLimitValue::Window {
                    percent_used,
                    less_than_one_percent_left,
                    resets_at,
                    details,
                } => {
                    let left = (100.0 - percent_used).clamp(0.0, 100.0);
                    let mut value = render_status_limit_progress_bar(left);
                    value.push(' ');
                    if *less_than_one_percent_left {
                        value.push_str("<1% left");
                    } else {
                        value.push_str(&format_status_limit_summary(left));
                    }
                    if let Some(reset) = resets_at {
                        value.push_str(&format!(" (resets {reset})"));
                    }
                    if let Some(details) = details {
                        value.push(' ');
                        value.push_str(details);
                    }
                    value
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
    (provider, fields): &ProviderSection,
    formatter: &FieldFormatter,
) -> Vec<ReportRow> {
    let mut rows = vec![ReportRow {
        field: None,
        lines: vec![provider.clone().bold().into()],
    }];
    let mut counts = BTreeMap::new();
    for (label, value) in fields {
        let occurrence = counts.entry(label).or_insert(0);
        *occurrence += 1;
        rows.push(ReportRow {
            field: (!value.is_empty()).then(|| StatusField {
                id: StatusFieldId::Provider(provider.clone(), label.clone(), *occurrence),
                label: label.clone(),
                value: value.clone(),
                url: None,
            }),
            lines: vec![Line::from(
                formatter.full_spans(label, vec![value.clone().into()]),
            )],
        });
    }
    rows
}

pub(super) fn providers_tab(sections: &[ProviderSection], width: u16) -> StatusTab {
    let width = usize::from(width);
    if width == 0 {
        return StatusTab::default();
    }
    let labels = sections
        .iter()
        .flat_map(|(_, fields)| fields.iter().map(|(label, _)| label));
    let formatter = FieldFormatter::from_labels(labels, width / 3, "  ");
    let mut rows = Vec::new();
    for section in sections {
        if !rows.is_empty() {
            rows.push(ReportRow::spacer());
        }
        rows.extend(provider_rows(section, &formatter));
    }
    formatter.layout(rows, width, "  ")
}
