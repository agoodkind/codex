//! [ag] Summarize completed operations separately from other calls.
use super::ToolGroup;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::transcript_view::git_operations::Outcome;
use crate::transcript_view::git_operations::Part;
use itertools::Itertools;
use ratatui::style::Stylize;
use ratatui::text::Span;

#[derive(Default, Clone)]
pub(super) struct Summary {
    names: Vec<String>,
    active: Option<String>,
    pub(super) outcomes: Vec<Outcome>,
    pub(super) operations: usize,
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
        let remaining = count - self.summary.operations;
        if remaining == 0 {
            return String::new();
        }
        if self.explored + self.ran == count {
            let ran = self.ran - self.summary.operations;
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
        let mut branches = std::collections::HashSet::new();
        for op in self
            .summary
            .outcomes
            .iter()
            .rev()
            .sorted_by_key(|op| op.category)
        {
            if op.category == 1 && !branches.insert(&op.parts) {
                continue;
            }
            clause(&mut line, format!("{} ", op.verb));
            for part in &op.parts {
                match part {
                    Part::Text(text) => line.push_span(Span::raw(*text), None),
                    Part::Name(name) => line.push_span(Span::raw(single_line(name)).bold(), None),
                    Part::Link(name, url) => {
                        line.push_span(Span::raw(single_line(name)).bold().underlined(), Some(url))
                    }
                }
            }
        }
        let text = self.remaining();
        if !text.is_empty() {
            clause(&mut line, text);
        }
        line
    }
}
