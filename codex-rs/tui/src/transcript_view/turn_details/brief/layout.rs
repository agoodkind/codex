//! [ag] Reserve both suffixes before admitting a target. Replay uses the same layout.
use super::Action;
use super::Brief;
use super::HyperlinkLine;
use super::Kind;
use super::Outcome;
use super::Part;
use super::ToolGroup;
use crate::history_cell::activity_preview::disclosure_indent;
use crate::line_truncation::middle_label;
use crate::line_truncation::truncate_line_with_ellipsis_if_overflow;
use ratatui::style::Stylize;
use ratatui::text::Span;

const MORE: usize = ", +999 more".len();
const FAILED: usize = ", 999 failed".len();

fn number(n: usize) -> String {
    match n {
        0..=999 => n.to_string(),
        1000..=999999 => format!("{}k", n / 1000),
        _ => format!("{}m", n / 1000000),
    }
}

fn count(n: usize, noun: &str) -> String {
    format!("{} {noun}{}", number(n), if n == 1 { "" } else { "s" })
}

#[derive(Default)]
pub(in crate::transcript_view) struct Row {
    pub(in crate::transcript_view) line: HyperlinkLine,
    pub(in crate::transcript_view) hidden: usize,
    pub(in crate::transcript_view) abbreviated: bool,
}

impl Brief {
    pub(super) fn total(&self) -> String {
        let mut parts = Vec::new();
        if self.executed != 0 {
            let unit = if self.tools == 0 { "command" } else { "tool" };
            parts.push(format!(
                "Ran {} {unit}{}",
                self.executed,
                if self.executed == 1 { "" } else { "s" }
            ));
        }
        if self.rejected > 0 {
            parts.push(format!("{} rejected", self.rejected));
        }
        if self.interrupted > 0 {
            parts.push(format!("{} interrupted", self.interrupted));
        }
        parts.join(", ")
    }

    pub(super) fn suffix(&self, hidden: usize) -> String {
        let mut text = String::new();
        if hidden > 0 {
            text.push_str(&format!(", +{} more", number(hidden)));
        }
        if self.failed > 0 {
            text.push_str(&format!(", {} failed", number(self.failed)));
        }
        text
    }

    pub(in crate::transcript_view) fn render(&self, width: u16) -> HyperlinkLine {
        self.row(width).line
    }

    pub(in crate::transcript_view) fn row(&self, width: u16) -> Row {
        self.fit(width, MORE + FAILED)
    }

    pub(in crate::transcript_view) fn fit(&self, width: u16, reserve: usize) -> Row {
        if self.checkouts.is_empty() {
            return self.fit_actions(self.actions.iter(), width, reserve);
        }

        // Only reconcile a later checkout if the original group still has room.
        // Saved and live groups use the same chronological decisions on resize.
        let mut actions: Vec<_> = self.actions.iter().collect();
        let mut paired = Vec::new();
        for checkout in &self.checkouts {
            let Action::Result(tree) = actions[checkout.tree] else {
                continue;
            };
            let mut tree = tree.clone();
            tree[0].parts.extend([
                Part::Text(checkout.relation),
                Part::Name(checkout.name.clone()),
            ]);
            paired.push((checkout, Action::Result(tree)));
        }
        for (checkout, combined) in &paired {
            if self
                .fit_actions(actions[..checkout.switch].iter().copied(), width, reserve)
                .hidden
                > 0
            {
                break;
            }
            actions[checkout.tree] = combined;
            if let Some(branch) = checkout.branch {
                actions[branch] = &Action::Joined;
            }
            actions[checkout.switch] = &Action::Joined;
        }
        self.fit_actions(actions.into_iter(), width, reserve)
    }

    fn fit_actions<'a>(
        &self,
        actions: impl Iterator<Item = &'a Action>,
        width: u16,
        reserve: usize,
    ) -> Row {
        let available =
            usize::from(width.saturating_sub(disclosure_indent(width))).saturating_sub(2);
        let mut row = Row::default();
        let mut body = HyperlinkLine::default();
        let mut previous = "";
        let mut run = 0;
        let mut reads = 0;
        let mut failed_read = false;
        // Below 43 columns keep room for a basic command count.
        let limit = available
            .saturating_sub(reserve)
            .max(available.min("Ran 2 commands".len()));
        let mut last_result: Option<&Outcome> = None;
        let mut last_verb = 0;
        for action in actions {
            if matches!(action, Action::Joined) {
                continue;
            }
            if row.hidden > 0 {
                row.hidden += 1;
                continue;
            }
            let first = body.line.spans.is_empty();
            let mut replace = false;
            let mut key = "";
            let mut next = match action {
                Action::Run(label) => {
                    if first || run > 0 {
                        run += 1;
                        replace = true;
                    }
                    if run > 1 || label.is_empty() {
                        format!("Ran {}", count(run.max(1), "command")).into()
                    } else {
                        label.clone().into()
                    }
                }
                Action::Read(name) => {
                    if first || reads > 0 {
                        reads += 1;
                        failed_read |= name.is_empty();
                        if failed_read {
                            replace = true;
                        }
                    }
                    key = "read";
                    if replace || name.is_empty() {
                        format!("Read {}", count(reads.max(1), "file")).into()
                    } else if previous == key {
                        name.clone().into()
                    } else {
                        named("Read ", name)
                    }
                }
                Action::Call(name) => {
                    key = "called";
                    if previous == key {
                        name.clone().into()
                    } else {
                        named("Called ", name)
                    }
                }
                Action::Label(label) => label.clone().into(),
                Action::Result(results) => {
                    if run >= 2 && results.iter().all(|op| op.kind == Kind::Inspection) {
                        run += 1;
                        replace = true;
                        format!("Ran {}", count(run, "command")).into()
                    } else {
                        let prior = last_result.take();
                        if let (Some(old), [op]) = (prior, results.as_slice())
                            && op.kind == Kind::Lookup
                            && op == old
                        {
                            last_result = Some(op);
                            continue;
                        }
                        let budget = if first {
                            limit
                        } else {
                            limit.saturating_sub(body.width() + 2)
                        };
                        let (kind, line) = result_line(results, previous, prior, budget);
                        key = kind;
                        last_result = results.first();
                        line
                    }
                }
                Action::Joined => unreachable!(),
            };
            if !replace && run > 0 {
                run = 0;
            }
            if key != "read" {
                reads = 0;
                failed_read = false;
            }
            if !matches!(action, Action::Result(_)) {
                last_result = None;
            }
            if replace || first {
                let room = if run > 1 {
                    available.saturating_sub(FAILED).max(limit)
                } else {
                    limit
                };
                if next.width() > room {
                    row.abbreviated = true;
                    next = shorten(next, room);
                }
                body = next;
            } else {
                let plural = matches!(
                    key,
                    "created worktree" | "removed worktree" | "created branch" | "deleted branch"
                ) && previous == key;
                let growth = if plural
                    && body
                        .line
                        .spans
                        .get(last_verb)
                        .is_some_and(|s| s.content.trim_end().eq_ignore_ascii_case(key))
                {
                    if key.ends_with("branch") { 2 } else { 1 }
                } else {
                    0
                };
                if body.width() + 2 + next.width() + growth > limit {
                    row.hidden = 1;
                    continue;
                }
                if growth > 0 {
                    let start: usize = body.line.spans[..last_verb].iter().map(Span::width).sum();
                    let head = &mut body.line.spans[last_verb].content;
                    *head = format!(
                        "{}{} ",
                        head.trim_end(),
                        if growth == 2 { "es" } else { "s" }
                    )
                    .into();
                    for link in &mut body.hyperlinks {
                        if link.columns.start >= start {
                            link.columns.start += growth;
                            link.columns.end += growth;
                        }
                    }
                }
                body.push_span(", ".into(), None);
                if previous != key {
                    last_verb = body.line.spans.len();
                }
                append(&mut body, next);
            }
            previous = key;
        }
        if self.executed == 0 && self.rejected + self.interrupted > 0 {
            body = self.total().into();
            row.hidden = 0;
        }
        let suffix = self.suffix(row.hidden);
        let room = available.saturating_sub(suffix.len());
        if body.width() > room {
            body = shorten(body, room);
            row.abbreviated = true;
        }
        row.line = "▸ ".into();
        append(&mut row.line, body);
        row.line.push_span(suffix.into(), None);
        row
    }
}

fn named(verb: &'static str, target: &str) -> HyperlinkLine {
    let mut line = HyperlinkLine::from(verb);
    line.push_span(Span::raw(target.to_owned()), None);
    line
}

fn result_line(
    results: &[Outcome],
    previous: &str,
    prior: Option<&Outcome>,
    budget: usize,
) -> (&'static str, HyperlinkLine) {
    let mut key = "";
    if let [op] = results {
        let short = op.compact.as_deref().unwrap_or(op);
        if let [Part::Link(label, url)] | [Part::Text("PR "), Part::Link(label, url), ..] =
            short.parts.as_slice()
            && let Some((repo, id)) = label.rsplit_once('#')
            && (op.kind == Kind::Lookup
                || (op.kind == Kind::Review && op.verb.starts_with("updated ")))
        {
            let (key, verb) = if op.kind == Kind::Lookup {
                ("viewed PR", "Viewed PR ")
            } else {
                ("updated PR", "Updated ")
            };
            let shared = previous == key
                && prior.is_some_and(|old| {
                    let old = old.compact.as_deref().unwrap_or(old);
                    old.parts.iter().any(|part| match part {
                        Part::Link(other, _) => {
                            other.rsplit_once('#').is_some_and(|(r, _)| r == repo)
                        }
                        _ => false,
                    })
                });
            let mut line = HyperlinkLine::from(if previous == key { "" } else { verb });
            let target = if shared
                || (previous != key
                    && (op.kind == Kind::Lookup || line.width() + label.len() > budget))
            {
                format!("#{id}")
            } else {
                label.clone()
            };
            line.push_span(Span::raw(target).bold().underlined(), Some(url));
            return (key, line);
        }
        if matches!(
            short.verb,
            "created worktree" | "removed worktree" | "created branch" | "deleted branch"
        ) && short.parts.len() == 1
        {
            key = short.verb;
            if previous == key {
                let mut line = HyperlinkLine::default();
                match &short.parts[0] {
                    Part::Directory(path, label) => {
                        super::super::directories::append(&mut line, path, label.clone())
                    }
                    Part::Name(name) => line.push_span(Span::raw(name.clone()).bold(), None),
                    _ => return ("", super::super::command_results::label(short).into()),
                }
                return (key, line);
            }
        }
    }
    let mut group = ToolGroup {
        call_count: 1,
        ..Default::default()
    };
    group.summary.outcomes.push(results.to_vec());
    let line = group.result_line(false);
    if line.width() > budget
        && let [op] = results
        && op.verb == "created worktree"
        && let [
            Part::Directory(path, label),
            Part::Text(" for branch " | " for new branch "),
            Part::Name(branch),
        ] = op.parts.as_slice()
    {
        let mut short = HyperlinkLine::from("Created ");
        super::super::directories::append(&mut short, path, label.clone());
        short.push_span(format!(" for {branch}").into(), None);
        return (key, short);
    }
    if line.width() > budget
        && let Some(short) = group.short_push_header("▸")
    {
        let mut short = *short;
        let first = &mut short.line.spans[0].content;
        *first = first.trim_start_matches("▸ ").to_owned().into();
        for link in &mut short.hyperlinks {
            link.columns.start -= 2;
            link.columns.end -= 2;
        }
        return (key, short);
    }
    (key, line)
}

fn append(dest: &mut HyperlinkLine, src: HyperlinkLine) {
    let offset = dest.source_width();
    dest.line.spans.extend(src.line.spans);
    dest.hyperlinks
        .extend(src.hyperlinks.into_iter().map(|mut link| {
            link.columns.start += offset;
            link.columns.end += offset;
            link
        }));
}

// Target spans occupy whole links. Shrink a target before trimming surrounding text.
fn shorten(mut line: HyperlinkLine, width: usize) -> HyperlinkLine {
    let mut excess = line.width().saturating_sub(width);
    let mut offset = 0;
    for span in &mut line.line.spans {
        if excess == 0 {
            break;
        }
        let size = span.width();
        if size > excess + 2 && (offset > 0 || line.hyperlinks.is_empty()) {
            let cut = middle_label(&span.content, size - excess);
            span.content = cut.into();
            let removed = size - span.width();
            for link in &mut line.hyperlinks {
                if link.columns.start > offset {
                    link.columns.start -= removed;
                }
                if link.columns.end > offset {
                    link.columns.end -= removed;
                }
            }
            excess = excess.saturating_sub(removed);
        }
        offset += span.width();
    }
    if line.width() > width {
        line.line = truncate_line_with_ellipsis_if_overflow(line.line, width);
        line.clip_hyperlinks_to_width(width.saturating_sub(1));
    }
    line
}
