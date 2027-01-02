//! [ag] Reserve both suffixes before admitting a target. Replay uses the same layout.
use super::Action;
use super::Brief;
use super::Entry;
use super::HyperlinkLine;
use super::Kind;
use super::Outcome;
use super::Part;
use super::ToolGroup;
use super::group::Phrase;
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
        if self.finished && self.executed > 0 {
            if self.rejected > 0 {
                text.push_str(&format!(", {} rejected", number(self.rejected)));
            }
            if self.interrupted > 0 {
                text.push_str(&format!(", {} interrupted", number(self.interrupted)));
            }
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
        if self.finished {
            let reserve = self.suffix(0).len();
            let full = self.fit(width, reserve);
            if full.hidden == 0 {
                return full;
            }
            return self.fit(width, self.suffix(self.executed).len());
        }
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
            let Action::Result(tree) = &actions[checkout.tree].action else {
                continue;
            };
            let mut tree = tree.clone();
            tree[0].parts.extend([
                Part::Text(checkout.relation),
                Part::Name(checkout.name.clone()),
            ]);
            paired.push((
                checkout,
                Entry {
                    action: Action::Result(tree),
                    phrase: None,
                    calls: 1,
                    priority: super::priority::Priority::Change,
                },
            ));
        }
        let joined = Entry {
            action: Action::Joined,
            phrase: None,
            calls: 0,
            priority: super::priority::Priority::Other,
        };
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
                actions[branch] = &joined;
            }
            actions[checkout.switch] = &joined;
        }
        self.fit_actions(actions.into_iter(), width, reserve)
    }

    fn fit_actions<'a>(
        &self,
        actions: impl Iterator<Item = &'a Entry>,
        width: u16,
        reserve: usize,
    ) -> Row {
        let available =
            usize::from(width.saturating_sub(disclosure_indent(width))).saturating_sub(2);
        let mut row = Row::default();
        let mut groups: Vec<(Option<Phrase>, HyperlinkLine)> = Vec::new();
        let mut used = 0;
        let mut run = 0;
        let mut reads = 0;
        let mut failed_read = false;
        let mut previous = "";
        let mut last_result: Option<&Outcome> = None;
        // Leave enough room for the quoted query before shortening a live file search.
        let reserve = if matches!(self.actions.first().map(|entry| &entry.action),
            Some(Action::Result(ops)) if matches!(ops.as_slice(), [op] if op.verb == "looked for files containing"))
        {
            reserve.min(self.suffix(self.executed).len())
        } else {
            reserve
        };
        let limit = available
            .saturating_sub(reserve)
            .max(available.min("Ran 2 commands".len()));
        for Entry {
            action,
            phrase,
            calls,
            ..
        } in actions
        {
            if matches!(action, Action::Joined) {
                continue;
            }
            if row.hidden > 0 {
                row.hidden += calls;
                continue;
            }
            let first = groups.is_empty();
            // Test each addition against the visible prefix. Once overflow starts, later
            // calls cannot change the grouping decisions for this width.
            let matched = phrase.as_ref().and_then(|incoming| {
                groups
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (group, _))| {
                        Some((group.as_ref()?.affinity(incoming)?, std::cmp::Reverse(i)))
                    })
                    .max()
                    .map(|(_, std::cmp::Reverse(i))| i)
            });
            let counting = run >= 2
                && matches!(action, Action::Result(ops) if ops.iter().all(|op| op.kind == Kind::Inspection));
            if let (Some(i), Some(incoming)) = (matched, phrase)
                && !counting
                && !failed_read
            {
                let mut combined = groups[i].0.as_ref().expect("matched phrase").clone();
                combined.extend(incoming);
                let other_width = used - groups[i].1.width();
                let mut next = combined.line(false);
                if other_width + next.width() > limit {
                    let compact = combined.line(true);
                    if compact.width() < next.width() {
                        next = compact;
                    }
                }
                if let Some(width) =
                    fit_row(&mut groups, Some(i), other_width + next.width(), limit)
                {
                    used = width;
                    groups[i] = (Some(combined), next);
                } else {
                    row.hidden = *calls;
                }
                if reads > 0 && matches!(action, Action::Read(_)) {
                    reads += 1;
                }
                run = 0;
                previous = "";
                last_result = None;
                continue;
            }
            let prior = last_result.take();
            let mut replace = false;
            let mut key = "";
            let mut next = match action {
                Action::Result(_)
                    if phrase
                        .as_ref()
                        .is_some_and(|p| p.family == super::group::Family::Combined) =>
                {
                    let combined = phrase.as_ref().unwrap();
                    combined.fit(limit.saturating_sub(used + usize::from(!first) * 2), first)
                }
                Action::Run(_) | Action::Program(..) | Action::Result(_)
                    if counting
                        || (run > 0 && matches!(action, Action::Run(_)))
                        || (run > 0
                            && matches!(action, Action::Program(..))
                            && groups[0].0.is_none()) =>
                {
                    run += 1;
                    replace = true;
                    format!("Ran {}", count(run, "command")).into()
                }
                Action::Run(label) => {
                    run = usize::from(first);
                    if label.is_empty() {
                        "Ran 1 command".into()
                    } else {
                        label.clone().into()
                    }
                }
                Action::Program(tool, task) => {
                    run = usize::from(first);
                    format!("Ran {tool} {task}").into()
                }
                Action::Read(name) => {
                    if first || reads > 0 {
                        reads += 1;
                        failed_read |= name.is_empty();
                        replace = failed_read;
                    }
                    if replace || name.is_empty() {
                        format!("Read {}", count(reads.max(1), "file")).into()
                    } else {
                        named("Read ", name)
                    }
                }
                Action::Call(name) => named("Called ", name),
                Action::Rich(image) => {
                    let mut line = HyperlinkLine::from("Viewed ");
                    append(&mut line, image.clone());
                    line
                }
                Action::Label(label) => label.clone().into(),
                Action::Target(verb, target, suffix) => format!("{verb} {target}{suffix}").into(),
                Action::Result(results) => {
                    let budget = if first {
                        limit
                    } else {
                        limit.saturating_sub(used + 2)
                    };
                    let (kind, line) = result_line(results, previous, prior, budget);
                    key = kind;
                    last_result = results.first();
                    line
                }
                Action::Joined => unreachable!(),
            };
            if !matches!(action, Action::Read(_)) {
                reads = 0;
                failed_read = false;
            }
            if !replace && !first {
                run = 0;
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
                groups.clear();
                used = next.width();
            } else if let Some(width) = fit_row(&mut groups, None, used + 2 + next.width(), limit) {
                used = width;
            } else {
                row.hidden = *calls;
                continue;
            }
            let mut topic = if replace { None } else { phrase.clone() };
            if let Some(topic) = &mut topic
                && key == "viewed PR"
                && previous == key
            {
                topic.qualify = true;
            }
            groups.push((topic, next));
            previous = key;
        }
        let mut body = HyperlinkLine::default();
        for (_, line) in groups {
            if !body.line.spans.is_empty() {
                body.push_span(", ".into(), None);
            }
            append(&mut body, line);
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

// Try later lists first. Commit shorter labels only when the whole row fits.
fn fit_row(
    groups: &mut [(Option<Phrase>, HyperlinkLine)],
    replacing: Option<usize>,
    mut width: usize,
    limit: usize,
) -> Option<usize> {
    if width <= limit {
        return Some(width);
    }
    let mut replacements = Vec::new();
    for (index, (phrase, line)) in groups.iter().enumerate().rev() {
        let Some(phrase) = phrase else {
            continue;
        };
        if Some(index) == replacing || phrase.calls < 2 {
            continue;
        }
        let shorter = phrase.line(true);
        if shorter.width() >= line.width() {
            continue;
        }
        width -= line.width() - shorter.width();
        replacements.push((index, shorter));
        if width <= limit {
            for (slot, label) in replacements {
                groups[slot].1 = label;
            }
            return Some(width);
        }
    }
    None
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
    let key = "";
    if let [op] = results {
        let short = op.compact.as_deref().unwrap_or(op);
        if let [Part::Link(label, url)] | [Part::Text("PR "), Part::Link(label, url), ..] =
            short.parts.as_slice()
            && let Some((repo, id)) = label.rsplit_once('#')
            && ((op.kind == Kind::Lookup && op.verb == "viewed")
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
    }
    let mut group = ToolGroup {
        call_count: 1,
        ..Default::default()
    };
    group.summary.outcomes.push(results.to_vec());
    let line = group.result_line(false);
    if line.width() > budget
        && let [op] = results
        && op.verb == "looked for files containing"
        && let [Part::Name(query), Part::Text(" in "), Part::Name(scope)] = op.parts.as_slice()
    {
        let mut short = named("Searched for ", query);
        if short.width() + 4 + Span::raw(scope.as_str()).width() <= budget {
            short.push_span(" in ".into(), None);
            short.push_span(Span::raw(scope.clone()).bold(), None);
        }
        return (key, short);
    }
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

pub(in crate::transcript_view::turn_details) fn append(
    dest: &mut HyperlinkLine,
    src: HyperlinkLine,
) {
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
        if size > excess + 2
            && (offset > 0 || line.hyperlinks.is_empty() && !span.content.ends_with(' '))
        {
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
