//! [ag] Measure saved events locally without printing commands or output.
use super::super::Kind;
use super::super::Outcome;
use super::*;
use pretty_assertions::assert_eq;
use std::collections::BTreeMap;
use std::hash::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::io::BufRead;
use std::time::Instant;

fn fingerprint(value: impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

// Compare local runs from the same toolchain without recording arguments or output.
#[derive(serde::Serialize, serde::Deserialize)]
struct Record {
    class: String,
    command: u64,
    heading: u64,
    input: u64,
    event: usize,
    action: String,
}

fn class(ops: &[Outcome]) -> &'static str {
    match ops {
        [] => "raw",
        [op] if op.kind == Kind::Attempt => match op.parts.as_slice() {
            [
                Part::Text("run "),
                Part::Name(name),
                Part::Text(" (exit "),
                _,
                _,
            ] if op.verb == "tried to" => {
                if name.contains(' ') {
                    "subcommand"
                } else {
                    "executable"
                }
            }
            _ if op.verb != "tried to" => "status",
            _ if op
                .parts
                .iter()
                .filter(|p| matches!(p, Part::Name(_)))
                .count()
                > 1 =>
            {
                "target"
            }
            _ => "operation",
        },
        _ => "specialized",
    }
}

#[test]
#[ignore = "Set ACTIVITY_SESSIONS to directories containing local session records"]
fn ag_compare_saved_commands() -> std::io::Result<()> {
    let dirs = std::env::var_os("ACTIVITY_SESSIONS").expect("Set ACTIVITY_SESSIONS");
    let cutoff = std::env::var("ACTIVITY_BEFORE_UTC").ok();
    let mut before = Duration::ZERO;
    let mut after = Duration::ZERO;
    let mut rendering = Duration::ZERO;
    let mut records = BTreeMap::new();
    let mut nonzero = 0;
    let mut failures = [0usize; 5];
    let mut counts = [0usize; 5];
    let mut ids = std::collections::HashSet::new();
    for dir in std::env::split_paths(&dirs) {
        let mut paths = std::fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.sort();
        for path in paths {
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
                let failed = output.exit_code.is_some_and(|e| e != 0);
                if failed {
                    nonzero += 1
                }
                let mut summary = codex_transcript_format::tools::Summary::default();
                if !new.is_empty() {
                    summary.outcomes.push(new.clone())
                }
                let raw = crate::exec_command::strip_bash_lc_and_escape(&call.command);
                let start = Instant::now();
                let header = codex_transcript_format::tools::Header {
                    summary: &summary,
                    last_call: Some(&raw),
                    call_count: 1,
                    declined: 0,
                    explored: 0,
                    ran: 1,
                };
                let mut line = crate::terminal_hyperlinks::HyperlinkLine::default();
                header.write(&mut line, "▸", false);
                rendering += start.elapsed();
                let key = fingerprint(item["id"].as_str().unwrap());
                let row = Record {
                    class: if failed { class(&new) } else { "success" }.to_owned(),
                    command: fingerprint(&call.command),
                    heading: fingerprint((line.line.to_string(), output.activity.label.get())),
                    input: fingerprint((
                        &call.command,
                        output.exit_code,
                        output.aggregated_output(),
                    )),
                    event: nonzero,
                    action: new
                        .first()
                        .filter(|op| op.kind == Kind::Attempt)
                        .map(|op| {
                            let mut template = op.verb.to_owned();
                            for part in &op.parts {
                                if let Part::Text(text) = part {
                                    template.push_str(text);
                                } else {
                                    template.push('_');
                                }
                            }
                            template
                        })
                        .unwrap_or_default(),
                };
                assert!(records.insert(key, row).is_none());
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
    eprintln!("Single-command heading rendering: {rendering:?}");
    if let Some(path) = std::env::var_os("ACTIVITY_REPORT") {
        use std::io::Write;
        let mut writer = std::io::BufWriter::new(std::fs::File::create_new(path)?);
        serde_json::to_writer(&mut writer, &records)?;
        writer.flush()?;
    }
    if let Some(path) = std::env::var_os("ACTIVITY_BASELINE") {
        let baseline: BTreeMap<u64, Record> =
            serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
        assert_eq!(baseline.len(), records.len());
        let mut transitions = BTreeMap::new();
        let mut calls = 0;
        let mut distinct = std::collections::HashSet::new();
        for (key, old) in &baseline {
            let current = &records[key];
            assert_eq!(old.input, current.input);
            if !matches!(old.class.as_str(), "raw" | "subcommand" | "executable") {
                assert_eq!(
                    old.heading, current.heading,
                    "changed protected heading at event {}",
                    old.event
                );
                continue;
            }
            calls += 1;
            distinct.insert(old.command);
            *transitions
                .entry((&old.class, &current.class))
                .or_insert(0usize) += 1;
        }
        eprintln!(
            "Compared {calls} calls and {} distinct commands: {transitions:?}",
            distinct.len()
        );
    }
    eprintln!(
        "Nonzero exits by label (raw, status, executable only, attempt, specialized): {failures:?}"
    );
    eprintln!(
        "total, existing, updated, empty successes, redundant labels: {counts:?}. Parser baseline {before:?}, updated {after:?}"
    );
    Ok(())
}
