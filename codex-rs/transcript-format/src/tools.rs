//! [ag] Summarize completed operations separately from other calls.
use codex_command_results::Kind;
use codex_command_results::Outcome;
use codex_command_results::Part;
use itertools::Itertools;
use ratatui::style::Stylize;
use ratatui::text::Span;

#[derive(Default, Clone)]
pub struct Summary {
    names: Vec<String>,
    active: Option<String>,
    // Each entry represents one command, even when it created several PRs.
    pub outcomes: Vec<Vec<Outcome>>,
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
    pub fn record(&mut self, names: Vec<String>, active: Option<&String>) {
        // Turn indexing visits cells newest first.
        self.names.extend(names.into_iter().rev());
        if self.active.is_none() {
            self.active = active.cloned();
        }
    }

    // Each command still occupies its own result slot and retains its expanded details.
    fn review_pair(&self) -> Option<(&str, [(&str, &str); 2])> {
        let mut results = self.outcomes.iter().rev();
        let [first] = results.next()?.as_slice() else {
            return None;
        };
        let [second] = results.next()?.as_slice() else {
            return None;
        };
        fn review(op: &Outcome) -> Option<(&str, &str)> {
            let op = op.compact.as_deref().unwrap_or(op);
            match op.parts.as_slice() {
                [Part::Link(label, url)] | [Part::Text("PR "), Part::Link(label, url)]
                    if url.starts_with("https://github.com/") && url.contains("/pull/") =>
                {
                    Some((label, url))
                }
                _ => None,
            }
        }
        if first.kind != second.kind || first.verb != second.verb {
            return None;
        }
        let (left, url) = review(first)?;
        let (right, other) = review(second)?;
        let (repo, _) = left.rsplit_once('#')?;
        let (other_repo, _) = right.rsplit_once('#')?;
        if url == other {
            return None;
        }
        let verb = match first.verb {
            "updated the description of" => "updated the descriptions of",
            "updated the title of" => "updated the titles of",
            "updated the title and description of" => "updated the titles and descriptions of",
            "added a comment to" => "commented on",
            "viewed" | "checked" | "closed" | "merged" => first.verb,
            _ => return None,
        };
        let second_label = if repo.eq_ignore_ascii_case(other_repo) {
            &right[other_repo.len()..]
        } else {
            right
        };
        Some((verb, [(left, url), (second_label, other)]))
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

pub trait HeaderLine {
    fn push_span(&mut self, span: Span<'static>, destination: Option<&str>);
    fn directory(&mut self, path: &str, label: String);
}

pub struct Header<'a> {
    pub summary: &'a Summary,
    pub last_call: Option<&'a str>,
    pub call_count: usize,
    pub declined: usize,
    pub explored: usize,
    pub ran: usize,
}

impl Header<'_> {
    fn remaining(&self) -> String {
        let count = self.call_count;
        if count == 1 && self.summary.outcomes.is_empty() {
            return single_line(self.last_call.unwrap_or_default());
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

    pub fn has_short_header(&self, arrow: &str) -> bool {
        let has_title = self.summary.outcomes.iter().flatten().any(|op| {
            op.push
                .as_ref()
                .and_then(|push| push.known.as_ref())
                .is_some_and(|pr| !pr.title.is_empty())
        });
        arrow != "▾" && has_title
    }

    pub fn write(&self, line: &mut dyn HeaderLine, arrow: &str, numbers_only: bool) {
        if arrow == "▾"
            && self.call_count > 1
            && self.declined == 0
            && self.explored + self.ran == self.call_count
        {
            line.push_span(format!("Ran {} commands", self.call_count).into(), None);
            return;
        }
        if self.call_count == 1 && self.summary.outcomes.is_empty() {
            line.push_span(self.remaining().into(), None);
            return;
        }
        let mut first = true;
        let mut clause = |line: &mut dyn HeaderLine, mut text: String| {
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
        let mut grouped = 0;
        if compact && let Some((verb, links)) = self.summary.review_pair() {
            clause(line, format!("{verb} "));
            for (index, (name, url)) in links.into_iter().enumerate() {
                if index != 0 {
                    line.push_span(" and ".into(), None);
                }
                line.push_span(Span::raw(single_line(name)).bold().underlined(), Some(url));
            }
            grouped = 2;
        }
        let mut shown = grouped;
        let mut calls_shown = grouped;
        let mut extra_results = 0;
        for results in self.summary.outcomes.iter().rev().skip(grouped) {
            if results.is_empty() {
                calls_shown += 1;
                continue;
            }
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
                if numbers_only
                    && let Some(pr) = op.push.as_ref().and_then(|push| push.known.as_ref())
                {
                    clause(line, "pushed to ".into());
                    let label = format!("PR #{}", pr.number());
                    line.push_span(Span::raw(label).bold().underlined(), Some(&pr.url));
                    continue;
                }
                let op = if compact {
                    op.compact.as_deref().unwrap_or(op)
                } else {
                    op
                };
                clause(
                    line,
                    if op.verb.is_empty() {
                        String::new()
                    } else {
                        format!("{}{}", op.verb, if op.parts.is_empty() { "" } else { " " })
                    },
                );
                for part in &op.parts {
                    match part {
                        Part::Text(text) => line.push_span(Span::raw(*text), None),
                        Part::Name(name) => {
                            line.push_span(Span::raw(single_line(name)).bold(), None)
                        }
                        Part::Directory(path, label) => {
                            let label = single_line(if compact { label } else { path });
                            line.directory(path, label);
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
            clause(line, format!("{extra_results} more {noun}"));
        }
        let text = if compact {
            // [ag] A pending call has no outcome yet. Its input stays in the expanded group.
            let pending = usize::from(self.summary.active.is_some());
            let remaining = (self.call_count - calls_shown).saturating_sub(pending);
            let mut suffix = match remaining {
                0 => String::new(),
                1 => "1 tool".into(),
                n => format!("{n} tools"),
            };
            if remaining > 0 && self.declined == 0 {
                suffix.insert_str(0, "ran ");
            }
            if self.declined > 0 {
                suffix.push_str(&format!(" · {} declined", self.declined));
            }
            suffix
        } else {
            self.remaining()
        };
        if !text.is_empty() {
            clause(line, text);
        }
    }
}

impl<'a> Header<'a> {
    pub fn short_review_links(&self) -> Option<(&'static str, Vec<(&'a str, &'a str)>)> {
        let mut results = self.summary.outcomes.iter().rev().flatten();
        let first = results.next()?;
        let verb = match first.kind {
            Kind::NewReview if first.verb == "created" => "Created",
            Kind::Review if first.verb.starts_with("updated ") => "Updated",
            _ => return None,
        };
        let mut links = Vec::new();
        for outcome in std::iter::once(first).chain(results).take(2) {
            if outcome.kind != first.kind || outcome.verb != first.verb {
                return None;
            }
            let [Part::Text("PR "), Part::Link(label, url), ..] = outcome.parts.as_slice() else {
                return None;
            };
            links.push((label.as_str(), url.as_str()));
        }
        Some((verb, links))
    }
}
