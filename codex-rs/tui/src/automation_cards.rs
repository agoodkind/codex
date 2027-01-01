//! Show the automation details that preceded an assistant reply in this turn.
use crate::history_cell::HistoryRenderMode;
use crate::inline_visualization::InlineVisualizationContext;
use crate::markdown_render::ListSpacing;
use crate::terminal_hyperlinks::HyperlinkLine;
use ratatui::style::Stylize;
use ratatui::text::Line;
use std::collections::HashMap;
use std::path::Path;
use unicode_width::UnicodeWidthStr;

mod directive; // [ag] Recognize automation references in assistant text.
mod recurrence; // [ag] Describe simple recurrence rules.
mod tasks; // [ag] Preserve the task state for each message.
pub(crate) use directive::contains;
pub(crate) use directive::pending;
use tasks::Card;
pub(crate) use tasks::Cards;
pub(crate) use tasks::Turns;
pub(crate) use tasks::tasks;

#[cfg(test)]
mod tests;

impl Cards {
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
        let card = directive::resolve(self, line)?;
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
