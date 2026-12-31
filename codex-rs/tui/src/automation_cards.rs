//! Show the automation details that preceded an assistant reply in this turn.
use crate::history_cell::HistoryRenderMode;
use crate::inline_visualization::InlineVisualizationContext;
use crate::markdown_render::ListSpacing;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_app_server_protocol::McpToolCallStatus;
use codex_app_server_protocol::ThreadItemPayload;
use ratatui::style::Stylize;
use ratatui::text::Line;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use unicode_width::UnicodeWidthStr;

const PREFIX: &str = "\u{e200}genui\u{e202}";
const SUFFIX: char = '\u{e201}';

#[derive(Clone, Debug)]
struct Card {
    title: String,
    schedule: Option<String>,
    status: Option<&'static str>,
}

/// Each message keeps its snapshot when a later tool updates the schedule.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cards(Option<Arc<HashMap<String, Card>>>);

#[derive(Default)]
pub(crate) struct Turns(HashMap<String, Cards>);

impl Turns {
    pub(crate) fn record(&mut self, turn: &str, item: &ThreadItemPayload) {
        if let Some(tasks) = tasks(item) {
            self.0.entry(turn.to_owned()).or_default().record(tasks);
        }
    }

    pub(crate) fn snapshot(&self, turn: &str) -> Cards {
        self.0.get(turn).cloned().unwrap_or_default()
    }
}

pub(crate) fn tasks(item: &ThreadItemPayload) -> Option<&[Value]> {
    let ThreadItemPayload::McpToolCall {
        server,
        tool,
        app_context,
        status: McpToolCallStatus::Completed,
        result: Some(result),
        error: None,
        ..
    } = item
    else {
        return None;
    };
    if server != "codex_apps"
        || app_context
            .as_ref()
            .is_some_and(|app| app.connector_id != "connector_openai_automations")
    {
        return None;
    }
    let outer = result.structured_content.as_ref()?;
    let body = outer.get("structuredContent").unwrap_or(outer);
    if outer["isError"] == true
        || body["isError"] == true
        || body["success"] == false
        || body["status"] == "ERROR"
    {
        return None;
    }
    match tool.as_str() {
        "automations.create" | "automations.update" if body["success"] == true => {
            Some(std::slice::from_ref(body.get("automation")?))
        }
        "automations.peek" => Some(body["automations"].as_array()?),
        _ => None,
    }
}

fn label(value: &Value) -> Option<String> {
    let text = crate::history_cell::sanitize_user_text(value.as_str()?.into())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}

// Only describe intervals without calendar restrictions.
fn interval(schedule: &str) -> Option<String> {
    let mut rules = schedule
        .lines()
        .filter_map(|line| line.strip_prefix("RRULE:"));
    let rule = rules.next()?;
    if rules.next().is_some() {
        return None;
    }
    let mut unit = None;
    let mut count = None;
    for part in rule.split(';') {
        match part.split_once('=')? {
            ("FREQ", frequency) if unit.is_none() => {
                unit = Some(match frequency {
                    "MINUTELY" => "minute",
                    "HOURLY" => "hour",
                    "DAILY" => "day",
                    "WEEKLY" => "week",
                    _ => return None,
                })
            }
            ("INTERVAL", number) if count.is_none() => count = Some(number.parse::<u32>().ok()?),
            _ => return None,
        }
    }
    let unit = unit?;
    match count.unwrap_or(1) {
        0 => None,
        1 => Some(format!("Every {unit}")),
        n => Some(format!("Every {n} {unit}s")),
    }
}

pub(crate) fn contains(source: &str) -> bool {
    source.contains(PREFIX)
}

pub(crate) fn pending(source: &str) -> bool {
    source.starts_with(PREFIX) || (!source.is_empty() && PREFIX.starts_with(source))
}

impl Cards {
    pub(crate) fn record(&mut self, tasks: &[Value]) {
        for task in tasks {
            let Some(id) = task["id"].as_str().filter(|id| !id.trim().is_empty()) else {
                continue;
            };
            let cards = Arc::make_mut(self.0.get_or_insert_with(Arc::default));
            let Some(title) = label(&task["title"]) else {
                cards.remove(id);
                continue;
            };
            let schedule =
                label(&task["display_schedule"]).or_else(|| interval(task["schedule"].as_str()?));
            let status = match task["schedule_status"].as_str() {
                Some("active") => Some("Active"),
                Some("paused") => Some("Paused"),
                Some("finished") => Some("Finished"),
                _ => None,
            };
            cards.insert(
                id.to_owned(),
                Card {
                    title,
                    schedule,
                    status,
                },
            );
        }
    }

    pub(crate) fn render(
        &self,
        source: &str,
        width: Option<usize>,
        cwd: &Path,
        mode: HistoryRenderMode,
        viewer: Option<&InlineVisualizationContext>,
        spacing: ListSpacing,
    ) -> Vec<HyperlinkLine> {
        if mode == HistoryRenderMode::Raw {
            return crate::terminal_hyperlinks::plain_hyperlink_lines(
                crate::history_cell::raw_lines_from_source(source),
            );
        }
        crate::markdown::render_markdown_agent_with_cards(
            source,
            width,
            Some(cwd),
            viewer,
            spacing,
            self,
        )
    }

    // Keep the Markdown in one document so reference links can span a card.
    pub(crate) fn rewrite<'a>(
        &self,
        source: &'a str,
        width: Option<usize>,
    ) -> (std::borrow::Cow<'a, str>, Placeholders) {
        let mut placeholders = Placeholders::default();
        if !contains(source) {
            return (source.into(), placeholders);
        }
        let mut rewritten = String::with_capacity(source.len());
        for (line, code) in crate::inline_visualization::lines_with_code_blocks(source) {
            if !code && let Some(rows) = self.directive(line.trim(), width) {
                let link = crate::inline_visualization::link_placeholder();
                rewritten.push_str(&format!("\n[•]({link})\n\n"));
                placeholders.0.insert(link, rows);
            } else {
                rewritten.push_str(line);
            }
        }
        (rewritten.into(), placeholders)
    }

    fn directive(&self, line: &str, width: Option<usize>) -> Option<Vec<HyperlinkLine>> {
        let json = line.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
        let payload = serde_json::from_str::<Value>(json).ok()?;
        let reference = match payload.get("type") {
            Some(kind) if kind == "display_automation" => &payload,
            None => payload.get("display_automation")?,
            _ => return None,
        };
        let card = reference["automation_id"]
            .as_str()
            .and_then(|id| self.0.as_ref()?.get(id));
        Some(match card {
            Some(card) => card.lines(width),
            None => vec![Line::from("Automation details unavailable".dim()).into()],
        })
    }
}

#[derive(Default)]
pub(crate) struct Placeholders(HashMap<String, Vec<HyperlinkLine>>);

impl Placeholders {
    pub(crate) fn contains(&self, destination: &str) -> bool {
        self.0.contains_key(destination)
    }

    pub(crate) fn expand(mut self, lines: Vec<HyperlinkLine>) -> Vec<HyperlinkLine> {
        if self.0.is_empty() {
            return lines;
        }
        let mut expanded = Vec::with_capacity(lines.len());
        for line in lines {
            if let [link] = line.hyperlinks.as_slice()
                && let Some(rows) = self.0.remove(&link.destination)
            {
                expanded.extend(rows);
            } else {
                expanded.push(line);
            }
        }
        expanded
    }
}

impl Card {
    fn lines(&self, width: Option<usize>) -> Vec<HyperlinkLine> {
        let detail = [self.schedule.as_deref(), self.status]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ");
        let width = width.unwrap_or(48).min(48);
        let inner = width.saturating_sub(4);
        let mut lines = Vec::new();
        if inner >= 8 {
            lines.push(Line::from(format!("╭{}╮", "─".repeat(inner + 2)).dim()).into());
        }
        for (text, title) in [(self.title.as_str(), true), (detail.as_str(), false)] {
            if text.is_empty() {
                continue;
            }
            let columns = if inner >= 8 { inner } else { width.max(1) };
            for row in textwrap::wrap(text, columns) {
                let padding = columns.saturating_sub(row.width());
                let span = if title {
                    row.into_owned().bold()
                } else {
                    row.into_owned().dim()
                };
                let line = if inner >= 8 {
                    Line::from(vec!["│ ".dim(), span, format!("{:padding$} │", "").dim()])
                } else {
                    Line::from(span)
                };
                lines.push(line.into());
            }
        }
        if inner >= 8 {
            lines.push(Line::from(format!("╰{}╯", "─".repeat(inner + 2)).dim()).into());
        }
        lines
    }
}
