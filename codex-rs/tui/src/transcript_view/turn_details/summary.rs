//! [ag] Summarize completed operations separately from other calls.
use super::ToolGroup;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::transcript_view::command_results::Kind;
use crate::transcript_view::command_results::Outcome;
use crate::transcript_view::command_results::Part;
use itertools::Itertools;
use ratatui::style::Stylize;
use ratatui::text::Span;

#[derive(Default, Clone)]
pub(super) struct Summary {
    names: Vec<String>,
    active: Option<String>,
    // Each entry represents one command, even when it created several PRs.
    pub(super) outcomes: Vec<Vec<Outcome>>,
}

fn single_line(label: &str) -> String {
    let mut lines = label.lines();
    let mut text = lines
        .next()
        .unwrap_or_default()
        .replace(char::is_control, " ");
    if lines.next().is_some() {
        text.push_str(" …");
    }
    text
}

impl Summary {
    pub(super) fn record(&mut self, names: Vec<String>, active: Option<&String>) {
        // Turn indexing visits cells newest first.
        self.names.extend(names.into_iter().rev());
        if self.active.is_none() {
            self.active = active.cloned();
        }
    }

    fn named_calls(&self, count: usize) -> String {
        let names = self
            .names
            .iter()
            .rev()
            .map(|name| single_line(name))
            .filter(|name| !name.is_empty())
            .unique()
            .collect_vec();
        match names.as_slice() {
            [] => format!("{count} tool calls"),
            [one] if count == 1 => format!("called {one}"),
            [one] => format!("called {one} {count} times"),
            [one, two] => format!("called {one} and {two}"),
            [one, two, three] => format!("called {one}, {two}, and {three}"),
            [one, two, three, rest @ ..] => {
                let n = rest.len();
                let noun = if n == 1 { "tool" } else { "tools" };
                format!("called {one}, {two}, {three}, and {n} other {noun}")
            }
        }
    }
}

impl ToolGroup {
    fn remaining(&self) -> String {
        let count = self.call_count;
        if count == 1 && self.summary.outcomes.is_empty() {
            return single_line(self.last_call.as_deref().unwrap_or_default());
        }
        if self.declined == count {
            return format!("Declined {count} commands");
        }
        let remaining = count - self.summary.outcomes.len();
        if remaining == 0 {
            return String::new();
        }
        if self.explored + self.ran == count {
            let ran = self.ran - self.summary.outcomes.len();
            let noun = if ran == 1 { "command" } else { "commands" };
            return match (self.explored, ran) {
                (0, _) => format!("ran {ran} {noun}"),
                (_, 0) => "explored files".into(),
                _ => format!("explored files · ran {ran} {noun}"),
            };
        }
        let mut text = self.summary.named_calls(remaining);
        if self.declined > 0 {
            text.push_str(&format!(" · {} declined", self.declined));
        }
        if let Some(active) = &self.summary.active {
            text.push_str(" · ");
            text.push_str(&single_line(active));
        }
        text
    }

    pub(super) fn header(&self, arrow: &str) -> HyperlinkLine {
        let mut line = HyperlinkLine::from(format!("{arrow} "));
        if self.call_count == 1 && self.summary.outcomes.is_empty() {
            line.push_span(self.remaining().into(), None);
            return line;
        }
        let mut first = true;
        let mut clause = |line: &mut HyperlinkLine, mut text: String| {
            if first {
                if let Some(initial) = text.get_mut(..1) {
                    initial.make_ascii_uppercase();
                }
                first = false;
            } else {
                line.push_span(", ".into(), None);
            }
            line.push_span(text.into(), None);
        };
        const INLINE_LIMIT: usize = 2;
        let compact = arrow != "▾" && !self.summary.outcomes.is_empty();
        let mut unique = std::collections::HashSet::new();
        let mut shown = 0;
        let mut calls_shown = 0;
        let mut extra_results = 0;
        for results in self.summary.outcomes.iter().rev() {
            let mut visible = false;
            let mut omitted = 0;
            for op in results {
                if matches!(op.kind, Kind::Push | Kind::Lookup) && !unique.insert(&op.parts) {
                    continue;
                }
                // An exit code qualifies a result and does not consume a separate slot.
                if op.kind != Kind::Failure {
                    if compact && shown == INLINE_LIMIT {
                        omitted += 1;
                        continue;
                    }
                    shown += 1;
                    visible = true;
                }
                let op = if compact {
                    op.compact.as_deref().unwrap_or(op)
                } else {
                    op
                };
                clause(&mut line, format!("{} ", op.verb));
                for part in &op.parts {
                    match part {
                        Part::Text(text) => line.push_span(Span::raw(*text), None),
                        Part::Name(name) => {
                            line.push_span(Span::raw(single_line(name)).bold(), None)
                        }
                        Part::Link(name, url) => line
                            .push_span(Span::raw(single_line(name)).bold().underlined(), Some(url)),
                    }
                }
            }
            if visible {
                calls_shown += 1;
                extra_results += omitted;
            }
        }
        if extra_results > 0 {
            let noun = if extra_results == 1 {
                "result"
            } else {
                "results"
            };
            clause(&mut line, format!("{extra_results} more {noun}"));
        }
        let text = if compact {
            let remaining = self.call_count - calls_shown;
            let mut suffix = match remaining {
                0 => String::new(),
                1 => "1 tool".into(),
                n => format!("{n} tools"),
            };
            if self.declined > 0 {
                suffix.push_str(&format!(" · {} declined", self.declined));
            }
            if let Some(active) = &self.summary.active {
                suffix.push_str(" · ");
                suffix.push_str(&single_line(active));
            }
            suffix
        } else {
            self.remaining()
        };
        if !text.is_empty() {
            clause(&mut line, text);
        }
        line
    }
}
