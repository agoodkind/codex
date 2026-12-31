//! [ag] Measure saved events locally without printing commands or output.
use super::*;
use std::io::BufRead;
use std::time::Instant;

#[test]
#[ignore = "Set ACTIVITY_SESSIONS to directories containing local session records"]
fn ag_compare_saved_commands() -> std::io::Result<()> {
    let dirs = std::env::var_os("ACTIVITY_SESSIONS").expect("Set ACTIVITY_SESSIONS");
    let cutoff = std::env::var("ACTIVITY_BEFORE_UTC").ok();
    let mut before = Duration::ZERO;
    let mut after = Duration::ZERO;
    let mut failures = [0usize; 5];
    let mut counts = [0usize; 5];
    let mut ids = std::collections::HashSet::new();
    for dir in std::env::split_paths(&dirs) {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
                let line = line?;
                if !line.contains("CommandExecution") || !line.contains("item_completed") {
                    continue;
                }
                let event: serde_json::Value = serde_json::from_str(&line)?;
                if let Some(end) = &cutoff
                    && event["timestamp"].as_str().expect("event timestamp") >= end.as_str()
                {
                    continue;
                }
                let item = &event["payload"]["item"];
                if item["type"] != "CommandExecution"
                    || item["source"] != "unified_exec_startup"
                    || !ids.insert(item["id"].as_str().unwrap().to_owned())
                {
                    continue;
                }
                let mut call =
                    completed("", item["aggregated_output"].as_str().unwrap_or_default());
                call.command = serde_json::from_value(item["command"].clone())?;
                call.parsed = serde_json::from_value(item["parsed_cmd"].clone())?;
                let output = call.output.as_mut().unwrap();
                output.exit_code = item["exit_code"].as_i64().map(|code| code as i32);
                let start = Instant::now();
                let old = codex_command_results::Turn::default().detect(
                    &call.command,
                    output.aggregated_output(),
                    None,
                    output.exit_code.unwrap_or(1),
                    super::super::plain_line,
                );
                before += start.elapsed();
                let start = Instant::now();
                let new = Turn::default().detect(&call);
                after += start.elapsed();
                counts[0] += 1;
                if !old.is_empty() {
                    counts[1] += 1;
                    assert!(new == old)
                }
                if !new.is_empty() {
                    counts[2] += 1
                }
                let output = call.output.as_ref().unwrap();
                if output.exit_code.is_some_and(|exit| exit != 0) {
                    let category = match new.as_slice() {
                        [] => 0,
                        [op] if op.kind == super::super::Kind::Attempt => {
                            if op.verb != "tried to" {
                                1
                            } else if op.parts.iter().any(|p| matches!(p, Part::Text(" (exit ")))
                                && op.parts.len() == 5
                                && op.parts[0] == Part::Text("run ")
                            {
                                2
                            } else {
                                3
                            }
                        }
                        _ => 4,
                    };
                    failures[category] += 1;
                }
                if output.exit_code == Some(0) {
                    let raw = output.aggregated_output();
                    if raw.trim().is_empty() {
                        counts[3] += 1
                    } else if output
                        .activity
                        .label
                        .get()
                        .is_some_and(|label| super::super::redundant(label, raw))
                    {
                        counts[4] += 1
                    }
                }
            }
        }
    }
    assert!(counts[0] > 0);
    eprintln!(
        "Nonzero exits by label (raw, status, executable only, attempt, specialized): {failures:?}"
    );
    eprintln!(
        "total, existing, updated, empty successes, redundant labels: {counts:?}. Parser baseline {before:?}, updated {after:?}"
    );
    Ok(())
}
