//! Summarize tool invocations on the full-screen conversation surface. The transcript, Find,
//! and scrollback retain their original cells, including command output.

use super::text::detail::Detail;
use super::*;
use crate::exec_cell::ExecCell;
use crate::history_cell::AgentMarkdownCell;
use crate::history_cell::AgentMessageCell;
use crate::history_cell::FinalMessageSeparator;
use crate::history_cell::UserHistoryCell;
use crate::history_cell::WebSearchCell;
use crate::history_cell::activity_preview::clipped_line;
use codex_command_results::group as command_group;
use codex_protocol::models::MessagePhase;
use codex_transcript_format::disclosure as controls;

pub(super) mod brief; // [ag] Update one compact row in first-seen action order.
pub(super) mod directories; // [ag] Show the shortest distinct directory labels.
mod related; // [ag] Combine confirmed operations in collapsed headings.
mod summary; // [ag] Format tool names and command results.
mod tools; // [ag] Expand individual results inside a group.

#[derive(Clone)]
pub(crate) enum TurnRow {
    Prompt {
        id: String,
        label: String,
    },
    Tools(Arc<ToolGroup>),
    Member {
        distance: usize,
        marks: Vec<brief::Mark>,
        command: Option<String>,
        additional: Vec<String>,
    },
    Hidden,
}

impl TurnRow {
    pub(crate) fn ids(&self) -> &[String] {
        match self {
            Self::Prompt { id, .. } => std::slice::from_ref(id),
            Self::Tools(group) => &group.ids,
            Self::Member { command, .. } => command.as_slice(),
            Self::Hidden => &[],
        }
    }

    /// Only the first command can share its cell with a separate group control.
    pub(super) fn first_command(&self) -> Option<&String> {
        match self {
            Self::Tools(group) if group.call_count > 1 => group.command.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn layout(
        &self,
        width: u16,
        expanded: bool,
        cell: Option<&dyn HistoryCell>,
        auxiliary: Vec<HyperlinkLine>,
        bidi_layout: bool,
        opened: &std::collections::HashSet<String>,
    ) -> TextLayout {
        let (group, command) = match self {
            Self::Tools(group) => (Some(group), &group.command),
            Self::Member { command, .. } => (None, command),
            _ => return TextLayout::new(auxiliary, width),
        };
        if let Some(message) =
            cell.and_then(crate::history_cell::thread_message::Message::from_cell)
        {
            let mut title = message.title.clone();
            title.line.spans[0] = if expanded { "▾ " } else { "▸ " }.into();
            let body = if expanded {
                crate::markdown::render_markdown_for_viewport_with_list_spacing(
                    &message.body,
                    Detail::Message.body_width(width),
                    crate::markdown_render::ListSpacing::Uniform,
                )
                .into_iter()
                .map(|line| {
                    let style = line.line.style.add_modifier(ratatui::style::Modifier::DIM);
                    line.style(style)
                })
                .collect()
            } else {
                Vec::new()
            };
            return Detail::Message
                .layout(body, auxiliary, width)
                .with_chat_header(title);
        }
        let first_open = self.first_command().is_some_and(|id| opened.contains(id));
        if command.is_some()
            && let Some(cell) = cell
            && (expanded || group.is_none())
            && (tools::uses_details(cell)
                || self
                    .marks()
                    .iter()
                    .any(|mark| mark.state == brief::State::Failed))
        {
            return self.tool_layout(cell, width, expanded, auxiliary, bidi_layout, opened);
        }
        let mut lines = Vec::new();
        let mut first = None;
        let mut detail = Detail::Plain;
        if (expanded || group.is_none())
            && let Some(cell) = cell
        {
            let nested = self.first_command().is_some();
            let open = if nested { first_open } else { expanded };
            if command.is_some() && open {
                detail = if nested || group.is_none() {
                    Detail::Nested
                } else {
                    Detail::Result
                };
                lines = bidi::session_lines(
                    cell.expanded_hyperlink_lines(detail.body_width(width)),
                    bidi_layout,
                );
            }
            let arrow = if open { "▾" } else { "▸" };
            for call in cell.tool_call_labels() {
                let label = call.replace(char::is_control, " ");
                if command.is_none() && group.is_some_and(|group| group.call_count == 1) {
                    detail = Detail::Result;
                    lines.push(clipped_line(
                        Line::from(label).dim(),
                        detail.body_width(width),
                    ));
                } else if command.is_none() {
                    let line = Line::from(format!("      {label}")).dim();
                    lines.push(clipped_line(line, width));
                } else if nested {
                    first = command.as_ref().map(|id| {
                        (
                            id.clone(),
                            HyperlinkLine::new(Line::from(format!("{arrow} {label}")).dim()),
                        )
                    });
                } else if group.is_none() {
                    return detail
                        .layout(lines, auxiliary, width)
                        .with_disclosure_control_at(
                            format!("  {arrow} {label}"),
                            /*source_offset*/ 0,
                        );
                }
            }
        }
        let mut layout = detail.layout(lines, auxiliary, width);
        let Some(group) = group else { return layout };
        layout.first_command = first;

        if let Some(brief) = group.command_summary(expanded) {
            return layout.with_command_summary(Arc::clone(brief), expanded);
        }
        if expanded {
            return layout.with_group_header(group.header("▾"), !group.summary.outcomes.is_empty());
        }
        let heading = group.collapsed_heading();
        if let Some(short) = group.short_push_header("▸") {
            return layout.with_push_header(heading, short);
        }
        layout.with_group_header(heading, !group.summary.outcomes.is_empty())
    }
}

#[derive(Default)]
pub(super) struct TurnDetails {
    live_make: Option<command_results::Outcome>,
    preview: bool,
    // Rows follow canonical cell order, followed by one slot for the live tail.
    rows: Vec<Entry>,
    start: usize,
    source: Option<(usize, Option<EntryKey>)>,
    live: (Vec<String>, Vec<String>, bool, usize, Vec<String>),
    pending: Vec<(usize, Vec<String>)>,
    indexed_snapshot: bool,
    // Counts before the mutable tail, which is rebuilt whenever live activity changes.
    prior_activity_counts: std::collections::HashMap<String, usize>,
}

struct Entry {
    key: EntryKey,
    parent: Option<usize>,
    awaiting_prompt: bool,
    row: Option<TurnRow>,
}

#[derive(Clone, Default)]
pub(crate) struct ToolGroup {
    brief: Option<Arc<brief::Brief>>,
    slots: Vec<Option<usize>>,
    associations: command_group::Associations,
    anchor: Option<usize>,
    members: Vec<(usize, usize)>,
    command: Option<String>,
    additional: Vec<String>,
    ids: Vec<String>,
    call_count: usize,
    last_call: Option<String>,
    declined: usize,
    explored: usize,
    ran: usize,
    summary: summary::Summary,
}

pub(super) fn is_command(cell: &dyn HistoryCell) -> bool {
    !cell
        .as_any()
        .downcast_ref::<WebSearchCell>()
        .is_some_and(|search| search.is_completed() && !search.has_results())
}

fn summary_ids(cell: &dyn HistoryCell) -> Vec<String> {
    if let Some(search) = cell.as_any().downcast_ref::<WebSearchCell>() {
        vec![format!("web:{}", search.call_id())]
    } else if let Some(agent) = cell
        .as_any()
        .downcast_ref::<crate::multi_agents::CollabHistoryCell>()
    {
        agent.summary_ids()
    } else {
        cell.activity_ids()
    }
}

impl ToolGroup {
    fn command_summary(&self, expanded: bool) -> Option<&Arc<brief::Brief>> {
        self.brief
            .as_ref()
            .filter(|brief| !expanded || self.call_count > 1 || brief.has_issues())
    }

    fn collapsed_heading(&self) -> HyperlinkLine {
        self.header(controls::collapsed_control(self.last_call.as_deref()))
    }

    // Walk backwards so completion and phase information are known before folding a row.
    fn push(&mut self, rows: &mut [Entry], index: usize, ids: Vec<String>, mut calls: Vec<String>) {
        self.anchor = Some(index);
        self.members.push((index, self.ids.len()));
        let key = rows[index].key;
        rows[index].row = Some(TurnRow::Hidden);
        self.ids
            .extend(ids.into_iter().map(|id| format!("summary:{id}")));
        if key != EntryKey::Live {
            self.ids.push(format!("work:{key:?}"));
        }
        // Cells arrive newest first, but each cell's labels are chronological.
        // Expanded rows read their labels directly from the original cells.
        self.call_count += calls.len();
        if self.last_call.is_none() {
            self.last_call = calls.pop();
        }
    }

    fn finish(&mut self, rows: &mut [Entry], cells: &[Arc<dyn HistoryCell>]) {
        if let Some(anchor) = self.anchor {
            let mut group = std::mem::take(self);
            if group.call_count == 1
                && cells
                    .get(anchor)
                    .and_then(|cell| cell.as_any().downcast_ref::<WebSearchCell>())
                    .is_some_and(|search| search.is_completed() && !search.has_results())
            {
                rows[anchor].row = None;
                return;
            }
            if group.ids.is_empty() {
                group.ids.push("work:Live".into());
            }
            group.reconcile(cells);
            rows[anchor].row = Some(TurnRow::Tools(Arc::new(group)));
        }
    }
}

impl TurnDetails {
    pub(super) fn child_keys(&self, parent: usize) -> impl Iterator<Item = EntryKey> + '_ {
        self.rows
            .iter()
            .enumerate()
            .filter_map(move |(index, entry)| {
                let member = matches!(entry.row, Some(TurnRow::Member { distance, .. }) if index - distance == parent);
                (entry.parent == Some(parent) || member).then_some(entry.key)
            })
    }

    fn index_turn(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        latest: bool,
        active: Option<&dyn HistoryCell>,
        links: &mut push_links::Links,
        snapshot: Option<&ViewSnapshot>,
    ) {
        let rows = &mut self.rows;
        let start = rows.len();
        let has_prompt = cells
            .first()
            .is_some_and(|cell| cell.as_any().is::<UserHistoryCell>());
        let keys = cells
            .iter()
            .map(EntryKey::cell)
            .chain(latest.then_some(EntryKey::Live));
        rows.extend(keys.map(|key| Entry {
            key,
            parent: None,
            awaiting_prompt: false,
            row: None,
        }));
        let rows = &mut rows[start..];
        let mut group = ToolGroup::default();
        if latest && !self.live.0.is_empty() {
            group.declined = self.live.3;
            if let Some(running) = &self.live_make {
                group.summary.outcomes.push(vec![running.clone()]);
            } else {
                group
                    .summary
                    .record(self.live.4.clone(), self.live.0.last());
            }
            group.push(rows, cells.len(), self.live.1.clone(), self.live.0.clone());
        }
        let mut completion = None;
        let mut separator = None;
        let mut fold = false;
        let mut plan_answer = None;
        let mut hidden_count = 0;
        let mut searches = std::collections::HashSet::new();
        let mut waits = std::collections::HashSet::new();
        let mut commands = command_results::Turn::with_lookups(
            cells
                .iter()
                .filter_map(|cell| cell.as_any().downcast_ref::<ExecCell>())
                .flat_map(ExecCell::iter_calls),
        );
        for (index, cell) in cells.iter().enumerate().rev() {
            if crate::thread_transcript::is_hidden_activity_detail(cell) {
                continue;
            }
            // Keep older calls outside the group whose disclosure is pinned on screen.
            if group.anchor.is_some_and(|anchor| {
                snapshot
                    .and_then(|snap| snap.pinned.get(&rows[anchor].key))
                    .is_some_and(|layout| layout.disclosure)
            }) {
                group.finish(rows, cells);
            }
            let any = cell.as_any();
            // A live web search can leave its provisional cell before the completed one.
            if let Some(search) = any.downcast_ref::<WebSearchCell>()
                && !searches.insert(search.call_id())
            {
                rows[index].row = Some(TurnRow::Hidden);
                continue;
            }
            let markdown = any.downcast_ref::<AgentMarkdownCell>();
            let phase = markdown.and_then(|message| message.phase.as_ref());
            let wait = any
                .downcast_ref::<crate::multi_agents::CollabHistoryCell>()
                .and_then(|cell| cell.wait());
            if let Some((id, _)) = wait
                && !waits.insert(id)
            {
                rows[index].row = Some(TurnRow::Hidden);
                continue;
            }
            let calls = cell.tool_call_labels();
            let exec = any.downcast_ref::<ExecCell>();
            let mut outcomes = Vec::new();
            let mut summarized = Vec::new();
            if let Some(exec) = exec {
                for (index, call) in exec
                    .iter_calls()
                    .filter(|c| !c.is_user_shell_command())
                    .enumerate()
                {
                    let mut results = commands.detect(call);
                    for outcome in &mut results {
                        links.decorate(&call.call_id, outcome);
                    }
                    if !results.is_empty() {
                        summarized.push(index);
                        outcomes.push(results);
                    }
                }
            }
            // [ag] Keep thread messages and new review links visible when the turn folds.
            let thread_message =
                crate::history_cell::thread_message::Message::from_cell(cell.as_ref()).is_some();
            if matches!(wait, Some((_, true))) {
                self.pending.push((start + index, calls.clone()));
            }
            if wait.is_some() || command_group::standalone(thread_message, &outcomes) {
                group.finish(rows, cells);
                group.summary.outcomes = outcomes.into_iter().rev().collect();
                group.push(rows, index, summary_ids(cell.as_ref()), calls);
                group.finish(rows, cells);
                continue;
            }
            if let Some(done) = any.downcast_ref::<FinalMessageSeparator>() {
                // /review can complete another turn under the same prompt.
                // A live timestamp can arrive immediately after an untimed replay marker.
                if separator.is_none_or(|(next, _)| next != index + 1)
                    || done.display_label().is_some()
                {
                    separator = Some((index, done));
                }
                fold = false;
            } else if !fold
                && separator.is_some()
                && any.is::<crate::history_cell::ProposedPlanCell>()
            {
                // [ag] Plan mode can split one reply into an unlabeled answer and a plan.
                plan_answer = index.checked_sub(1);
                fold = true;
            } else if phase == Some(&MessagePhase::FinalAnswer)
                || (separator.is_some()
                    && (!fold || plan_answer == Some(index))
                    && markdown.is_some()
                    && phase.is_none())
            {
                // The immutable preview has no turn metadata. Only there can
                // an explicit final answer stand in for the completion marker.
                fold |= self.preview || separator.is_some();
            } else if fold
                && phase != Some(&MessagePhase::PartialAnswer)
                && (!calls.is_empty() || markdown.is_some() || any.is::<AgentMessageCell>())
            {
                if self.preview {
                    rows[index].row = Some(TurnRow::Hidden);
                    continue;
                }
                if has_prompt {
                    rows[index].parent = Some(start);
                    hidden_count += calls.len().max(1);
                    if let Some((at, done)) = separator.take() {
                        rows[at].row = Some(TurnRow::Hidden);
                        completion.get_or_insert(done);
                    }
                } else {
                    // Only the leading fragment can gain a prompt from an earlier page.
                    rows[index].awaiting_prompt = start == 0;
                }
            }
            if cell.is_pending_tool() {
                self.pending.push((start + index, calls.clone()));
            }
            // Keep the patch's inline diff disclosure available for approval.
            if calls.is_empty() || any.is::<crate::history_cell::PatchHistoryCell>() {
                group.finish(rows, cells);
            } else {
                if summarized.len() < calls.len() {
                    let running = cell.is_pending_tool() || exec.is_some_and(ExecCell::is_active);
                    let names = cell
                        .tool_summary_names()
                        .into_iter()
                        .enumerate()
                        .filter_map(|(index, name)| (!summarized.contains(&index)).then_some(name))
                        .collect();
                    group
                        .summary
                        .record(names, calls.last().filter(|_| running));
                }
                if exec.is_some() {
                    let mut slot = group.summary.outcomes.len();
                    group.slots.extend((0..calls.len()).rev().map(|i| {
                        summarized.contains(&i).then(|| {
                            let current = slot;
                            slot += 1;
                            current
                        })
                    }));
                }
                group.summary.outcomes.extend(outcomes.into_iter().rev());
                group.declined += exec.map_or(0, ExecCell::declined_count);
                if let Some(exec) = exec
                    && !exec.is_active()
                    && exec.iter_calls().all(|call| {
                        call.output.as_ref().is_some_and(|output| {
                            command_group::has_result(
                                output.exit_code,
                                output.activity.label.get().is_some(),
                            )
                        })
                    })
                {
                    if exec.is_exploring_cell() && summarized.is_empty() {
                        group.explored += calls.len();
                    } else {
                        group.ran += calls.len();
                    }
                }
                group.push(rows, index, summary_ids(cell.as_ref()), calls);
            }
        }
        group.finish(rows, cells);
        directories::distinguish(rows);

        // A tool can start in one group and finish in another. Assign repeated member
        // IDs in chronological order so a late result never takes the original group's
        // expansion or focus. Rebuild the live tail from the same prefix on every update.
        let mut counts = std::collections::HashMap::new();
        for index in 0..rows.len() {
            let (head, tail) = rows.split_at_mut(index + 1);
            let Some(TurnRow::Tools(group)) = &mut head[index].row else {
                continue;
            };
            let group = Arc::make_mut(group);
            // A gap between calls does not close a group. A subsequent message does.
            let finished = !latest
                || self.preview
                || group.members.first().is_some_and(|(last, _)| {
                    cells.get(last + 1..).is_some_and(|rest| {
                        rest.iter()
                            .any(|cell| !crate::thread_transcript::is_hidden_activity_detail(cell))
                    })
                });
            let mut marks = brief::collect(group, cells, active, finished);
            for id in group.ids.iter_mut().rev() {
                if !id.starts_with("summary:") {
                    continue;
                }
                let count = counts.entry(id.clone()).or_insert_with(|| {
                    self.prior_activity_counts
                        .get(id)
                        .copied()
                        .unwrap_or_default()
                });
                if *count > 0 {
                    *id = format!("repeat:{count}:{id}");
                }
                *count += 1;
            }
            // Keep each command in its own history slot so Find, selection, and live
            // output use the same cell as the disclosure. Only the first shares a header.
            let mut members = std::mem::take(&mut group.members);
            let command_id = |(member, id): (usize, usize)| {
                cells
                    .get(member)
                    .map_or(self.live.2, |cell| is_command(cell.as_ref()))
                    .then(|| format!("command:{}", group.ids[id]))
            };
            let additional = |(member, id): (usize, usize)| {
                let count = cells
                    .get(member)
                    .map_or(self.live.0.len(), |cell| cell.tool_call_labels().len());
                tools::additional_ids(&group.ids, id, count)
            };
            let Some(anchor) = members.pop() else {
                unreachable!("Each tool group starts with an anchor");
            };
            group.command = command_id(anchor);
            group.additional = additional(anchor);
            if group.call_count == 1 {
                group.ids.extend(group.command.iter().cloned());
                continue;
            }
            for (member, id) in members {
                let command = command_id((member, id));
                tail[member - index - 1].row = Some(TurnRow::Member {
                    distance: member - index,
                    marks: marks.remove(&member).unwrap_or_default(),
                    command,
                    additional: additional((member, id)),
                });
            }
        }
        if !latest {
            self.prior_activity_counts.extend(counts);
        }
        if hidden_count > 0 {
            let label = completion
                .and_then(FinalMessageSeparator::display_label)
                .unwrap_or_else(|| match hidden_count {
                    1 => "1 previous message".into(),
                    count => format!("{count} previous messages"),
                });
            rows[0].row = Some(TurnRow::Prompt {
                id: format!("turn:{:?}", rows[0].key),
                label,
            });
        }
    }
}

impl TranscriptView {
    pub(crate) fn sync_cloud_preview(&mut self, cells: &[Arc<dyn HistoryCell>], enabled: bool) {
        if enabled && self.turn_details.is_none() {
            self.turn_details = Some(TurnDetails {
                preview: true,
                ..Default::default()
            });
        }
        self.sync_turn_details(cells, enabled, /*active*/ None);
    }

    pub(crate) fn sync_live_tool_summary(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        enabled: bool,
        active: Option<&dyn HistoryCell>,
    ) -> (Option<TurnRow>, bool) {
        self.sync_turn_details(cells, enabled, active);
        let summary = self.turn_row(cells, cells.len());
        let ids = summary.as_ref().map_or_else(
            || active.map_or_else(Vec::new, HistoryCell::activity_ids),
            |row| row.ids().to_vec(),
        );
        let expanded = self.sync_live_activity(cells, ids) && self.mode == HistoryRenderMode::Rich;
        (summary, expanded)
    }

    pub(crate) fn invalidate_turn_details_from(&mut self, index: usize) {
        if let Some(details) = &mut self.turn_details {
            details.source = None;
            if index < details.start {
                details.start = 0;
            }
        }
    }

    pub(crate) fn sync_turn_details(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        enabled: bool,
        active: Option<&dyn HistoryCell>,
    ) {
        if self.turn_details.is_some() != enabled {
            self.selection = None;
            self.select_mode = None;
            self.copy_mode = None;
            self.disclosure.focused = None;
            self.live_key = None;
            self.cache.clear();
            self.release_live_reading();
            self.turn_details = enabled.then(TurnDetails::default);
        }
        let snapshot = self
            .selection
            .as_ref()
            .map(|s| &s.snapshot)
            .or(self.held_reading.as_ref());
        let Some(details) = &mut self.turn_details else {
            return;
        };
        let held = snapshot.map(|snapshot| snapshot.cells.as_ref());
        // Appended calls keep their canonical ids while the snapshot paints its pinned rows.
        let replaced_history = held.filter(|held| {
            cells.get(..held.len()).is_none_or(|prefix| {
                prefix.last().map(EntryKey::cell) != held.last().map(EntryKey::cell)
            })
        });
        if details.indexed_snapshot && held.is_none() {
            details.start = 0;
            details.source = None;
            details.indexed_snapshot = false;
        }
        if replaced_history.is_some() && details.source.is_some() {
            return;
        }
        let cells = replaced_history.unwrap_or(cells);
        let source = (cells.len(), cells.last().map(EntryKey::cell));
        let live = active
            .map(|cell| {
                let declined = cell
                    .as_any()
                    .downcast_ref::<ExecCell>()
                    .map_or(0, ExecCell::declined_count);
                (
                    cell.tool_call_labels(),
                    summary_ids(cell),
                    is_command(cell),
                    declined,
                    cell.tool_summary_names(),
                )
            })
            .unwrap_or_default();
        let changed_tool = details.pending.iter().any(|(index, labels)| {
            cells
                .get(*index)
                .is_none_or(|cell| cell.tool_call_labels() != *labels)
        });
        let active_make = active
            .and_then(|cell| cell.as_any().downcast_ref::<ExecCell>())
            .and_then(|cell| cell.iter_calls().find_map(command_results::running_make));
        if details.source == Some(source)
            && details.live == live
            && !changed_tool
            && details.live_make == active_make
        {
            return;
        }
        if replaced_history.is_none() {
            details.live = live;
            details.live_make = active_make;
        }
        let mut start = details.start;
        if changed_tool
            || cells.get(start).map(EntryKey::cell)
                != details.rows.get(start).map(|entry| entry.key)
        {
            start = 0;
        }
        if start == 0 {
            details.prior_activity_counts.clear();
        }
        details.rows.truncate(start);
        details.pending.retain(|(index, _)| *index < start);
        let retained_end = held.map(<[_]>::len);
        let prompts = (start + 1..cells.len())
            .filter(|&i| Some(i) == retained_end || cells[i].as_any().is::<UserHistoryCell>());
        for end in prompts.chain([cells.len()]) {
            details.start = start;
            details.index_turn(
                &cells[start..end],
                end == cells.len(),
                active,
                &mut self.push_links,
                snapshot,
            );
            start = end;
        }
        details.indexed_snapshot = held.is_some();
        details.source = Some(source);
        // A standalone command gaining a sibling adds a second control at offset zero.
        if let Some(top) = self.visible.first()
            && top.layout.disclosure_row() == Some(top.row)
            && top.layout.first_command.is_none()
            && self
                .turn_row(cells, top.index)
                .is_some_and(|row| row.first_command().is_some())
        {
            let key = self.entry_key(cells, top.index);
            self.disclosure.anchor_control.get_or_insert((key, 0));
        }
        self.live_key = None;
        self.cache.clear_summaries();
    }

    pub(crate) fn turn_row(&self, cells: &[Arc<dyn HistoryCell>], index: usize) -> Option<TurnRow> {
        if self.detailed || self.mode != HistoryRenderMode::Rich {
            return None;
        }
        let details = self.turn_details.as_ref()?;
        let key = cells.get(index).map_or(EntryKey::Live, EntryKey::cell);
        let entry = details.rows.get(index).filter(|entry| entry.key == key)?;
        // A failed or exhausted page can leave these cells without a prompt.
        if self.preloaded_cloud
            && entry.awaiting_prompt
            && (self.history == TranscriptHistoryState::Partial || self.is_loading_history())
        {
            return Some(TurnRow::Hidden);
        }
        if let Some(parent) = entry.parent
            && let Some(TurnRow::Prompt { id, .. }) = &details.rows[parent].row
            && !self.disclosure.expanded.contains(id)
        {
            return Some(TurnRow::Hidden);
        }
        if let Some(TurnRow::Member { distance, .. }) = &entry.row
            && let Some(TurnRow::Tools(group)) = &details.rows[index - distance].row
            && !self.disclosure.is_expanded(&group.ids)
        {
            return Some(TurnRow::Hidden);
        }
        entry.row.clone()
    }
}

#[cfg(test)]
#[path = "turn_details_tests.rs"]
mod tests;
