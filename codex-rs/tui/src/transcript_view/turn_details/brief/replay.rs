//! [ag] Replay completed shell calls without executing them or logging their contents.
use super::*;
use crate::exec_cell::CommandOutput;
use crate::transcript_view::TranscriptView;
use codex_app_server_protocol::CommandExecutionSource;
use std::collections::HashSet;
use std::io::BufRead;
use std::time::Duration;

#[derive(Default, Debug)]
struct Stats {
    completed: usize,
    merges: usize,
    merge_before: usize,
    merge_after: usize,
    changes: usize,
    change_before: usize,
    change_after: usize,
    frames: usize,
    abbreviated: usize,
    earlier: usize,
    additional_hidden: usize,
    transitions: usize,
    overflows: usize,
    height_changes: usize,
    counters_displaced: usize,
    wrong_failures: usize,
    hidden_calls: usize,
    visible_links: usize,
    repeated_verbs: usize,
}

#[derive(Default)]
struct Previous {
    anchor: usize,
    hidden: usize,
    prefix: String,
}

fn check_frame(
    row: &TurnRow,
    anchor: usize,
    width: u16,
    previous: &mut Previous,
    stats: &mut Stats,
) {
    let TurnRow::Tools(group) = row else {
        panic!("missing group")
    };
    stats.frames += 1;
    let layout = row.layout(width, false, None, Vec::new(), false, &Default::default());
    stats.height_changes +=
        usize::from(layout.row_count() != 1 || layout.disclosure_row() != Some(0));
    let label = layout.activity_content().1.expect("group heading");
    let Some(brief) = &group.brief else {
        // A newly created review uses a dedicated full-width link row.
        *previous = Previous::default();
        return;
    };
    let fitted = brief.row(width);
    stats.overflows += usize::from(
        fitted.line.width()
            + usize::from(crate::history_cell::activity_preview::disclosure_indent(
                width,
            ))
            > usize::from(width),
    );
    stats.abbreviated += usize::from(fitted.abbreviated);
    let extra = fitted.hidden.saturating_sub(brief.fit(width, 0).hidden);
    stats.earlier += usize::from(extra > 0);
    stats.additional_hidden += extra;
    let suffix = brief.suffix(fitted.hidden);
    stats.wrong_failures += usize::from(brief.failed > 0 && !label.ends_with(&suffix));
    let prefix = label.strip_suffix(&suffix).expect("missing counters");
    stats.hidden_calls += fitted.hidden;
    stats.visible_links += fitted.line.hyperlinks.len();
    // Count repeated action words in the actual heading without saving its contents.
    let mut verbs = HashSet::new();
    for clause in prefix.trim_start_matches("▸ ").split(", ") {
        if let Some(word) = clause.split_whitespace().next()
            && matches!(
                word,
                "Read"
                    | "Listed"
                    | "Viewed"
                    | "Checked"
                    | "Ran"
                    | "Called"
                    | "Created"
                    | "Removed"
                    | "Searched"
                    | "Compared"
            )
            && !verbs.insert(word)
        {
            stats.repeated_verbs += 1;
        }
    }
    if previous.anchor == anchor && previous.hidden > 0 {
        stats.transitions += usize::from(matches!(
            (previous.hidden, fitted.hidden),
            (9, 10) | (99, 100) | (999, 1000)
        ));
        if previous.prefix != prefix {
            stats.counters_displaced += 1;
            if stats.counters_displaced <= 10 {
                eprintln!(
                    "width={width} frame={} hidden={} -> {} previous_width={} next_width={}",
                    stats.frames,
                    previous.hidden,
                    fitted.hidden,
                    previous.prefix.len(),
                    prefix.len()
                );
            }
        }
    }
    *previous = Previous {
        anchor,
        hidden: fitted.hidden,
        prefix: prefix.to_owned(),
    };
}

// Compare the last live heading with the heading shown after a message closes it.
fn complete_group(
    view: &mut TranscriptView,
    cells: &mut Vec<Arc<dyn HistoryCell>>,
    stats: &mut [Stats; 3],
) {
    if cells.is_empty() {
        return;
    }
    let last = cells.len() - 1;
    let rows = &view.turn_details.as_ref().unwrap().rows;
    let anchor = match &rows[last].row {
        Some(TurnRow::Member { distance, .. }) => last - distance,
        _ => last,
    };
    let Some(TurnRow::Tools(group)) = &rows[anchor].row else {
        return;
    };
    let Some(before) = group.brief.clone() else {
        return;
    };
    let changes: HashSet<_> = before
        .actions
        .iter()
        .filter(|entry| entry.priority <= priority::Priority::Change)
        .filter_map(|entry| match &entry.action {
            Action::Result(ops) => ops.first()?.verb.split_whitespace().next(),
            Action::Target("Fetched", ..) => Some("fetched"),
            _ => None,
        })
        .collect();
    cells.push(Arc::new(crate::history_cell::AgentMarkdownCell::new(
        "Done.".into(),
        &crate::test_support::test_path_buf("/repo"),
    )));
    view.sync_turn_details(cells, true, None);
    cells.pop();
    let rows = &view.turn_details.as_ref().unwrap().rows;
    let Some(row @ TurnRow::Tools(group)) = &rows[anchor].row else {
        panic!("lost completed heading")
    };
    let after = group.brief.as_ref().unwrap();
    assert!(after.finished);
    for (stat, width) in stats.iter_mut().zip([48, 80, 120]) {
        let layout = row.layout(width, false, None, Vec::new(), false, &Default::default());
        stat.completed += 1;
        stat.height_changes +=
            usize::from(layout.row_count() != 1 || layout.disclosure_row() != Some(0));
        let fitted = after.row(width);
        stat.overflows += usize::from(
            fitted.line.width()
                + usize::from(crate::history_cell::activity_preview::disclosure_indent(
                    width,
                ))
                > usize::from(width),
        );
        let new = layout.activity_content().1.unwrap().to_ascii_lowercase();
        stat.wrong_failures += usize::from(!new.ends_with(&after.suffix(fitted.hidden)));
        if changes.is_empty() {
            continue;
        }
        let old = before.render(width).line.to_string().to_ascii_lowercase();
        let contains = |s: &str, word: &str| {
            s.split(|c: char| !c.is_ascii_alphabetic())
                .any(|s| s == word)
        };
        stat.changes += 1;
        stat.change_before += usize::from(changes.iter().any(|v| contains(&old, v)));
        stat.change_after += usize::from(changes.iter().any(|v| contains(&new, v)));
        if changes.contains("merged") {
            if !contains(&new, "merged") {
                let entry = &after.actions[0];
                let first = match &entry.action {
                    Action::Result(ops) => ops[0].verb,
                    _ => "other",
                };
                eprintln!(
                    "Merge outside heading at {width} columns: first={first} combined={} failed={} hidden={}",
                    entry.calls, after.failed, fitted.hidden
                );
            }
            stat.merges += 1;
            stat.merge_before += usize::from(contains(&old, "merged"));
            stat.merge_after += usize::from(contains(&new, "merged"));
        }
    }
}

#[test]
#[ignore = "Set ACTIVITY_SESSIONS to local rollout directories"]
fn ag_replay_command_groups() -> std::io::Result<()> {
    let dirs = std::env::var_os("ACTIVITY_SESSIONS").expect("Set ACTIVITY_SESSIONS");
    let cutoff = std::env::var("ACTIVITY_BEFORE_UTC").ok();
    let mut ids = HashSet::new();
    let mut stats: [Stats; 3] = std::array::from_fn(|_| Stats::default());
    let mut groups = 0usize;
    for dir in std::env::split_paths(&dirs) {
        let mut paths = std::fs::read_dir(dir)?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let mut cells: Vec<Arc<dyn HistoryCell>> = Vec::new();
            let mut previous: [Previous; 3] = std::array::from_fn(|_| Previous::default());
            let mut view = TranscriptView::default();
            let mut turn = String::new();
            for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
                let line = line?;
                if !line.contains("item_completed") {
                    continue;
                }
                let event: serde_json::Value = serde_json::from_str(&line)?;
                if cutoff
                    .as_ref()
                    .is_some_and(|end| event["timestamp"].as_str().unwrap() >= end.as_str())
                {
                    continue;
                }
                let payload = &event["payload"];
                if payload["type"] != "item_completed" {
                    continue;
                }
                let item = &payload["item"];
                if item["type"] == "Reasoning" {
                    continue;
                }
                let next = payload["turn_id"].as_str().unwrap_or_default();
                if item["type"] != "CommandExecution" || item["source"] != "unified_exec_startup" {
                    complete_group(&mut view, &mut cells, &mut stats);
                    cells.clear();
                    continue;
                }
                let id = item["id"].as_str().unwrap();
                if !ids.insert(id.to_owned()) {
                    continue;
                }
                if turn != next {
                    complete_group(&mut view, &mut cells, &mut stats);
                    turn = next.to_owned();
                    cells.clear();
                }
                if cells.is_empty() {
                    groups += 1;
                    previous = std::array::from_fn(|_| Previous::default());
                    view = TranscriptView::default();
                }
                let mut output = CommandOutput::new(
                    item["exit_code"].as_i64().unwrap_or_default() as i32,
                    item["aggregated_output"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                );
                output.activity.cwd = item["cwd"]
                    .as_str()
                    .and_then(|s| s.strip_prefix("file://"))
                    .map(Into::into);
                let call = ExecCall {
                    call_id: id.into(),
                    command: serde_json::from_value(item["command"].clone())?,
                    parsed: serde_json::from_value(item["parsed_cmd"].clone())?,
                    output: Some(output),
                    source: CommandExecutionSource::UnifiedExecStartup,
                    start_time: None,
                    duration: Some(Duration::ZERO),
                    interaction_input: None,
                };
                cells.push(Arc::new(ExecCell::new(call, false)));
                view.sync_turn_details(&cells, true, None);
                let rows = &view.turn_details.as_ref().unwrap().rows;
                let end = cells.len() - 1;
                let anchor = match &rows[end].row {
                    Some(TurnRow::Member { distance, .. }) => end - distance,
                    _ => end,
                };
                let row = rows[anchor].row.as_ref().unwrap();
                for (i, w) in [48, 80, 120].into_iter().enumerate() {
                    check_frame(row, anchor, w, &mut previous[i], &mut stats[i]);
                }
            }
            complete_group(&mut view, &mut cells, &mut stats);
        }
    }
    eprintln!("{} commands in {groups} groups", ids.len());
    assert!(!ids.is_empty());
    for (width, result) in [48, 80, 120].into_iter().zip(&stats) {
        eprintln!("{width} columns {result:?}");
    }
    for s in stats {
        assert_eq!(s.frames, ids.len());
        assert_eq!(
            s.overflows + s.height_changes + s.wrong_failures + s.counters_displaced,
            0
        );
    }
    Ok(())
}
