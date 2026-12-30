use super::super::Kind;
use super::super::Outcome;
use super::super::Part;
use super::super::github;
use super::super::pattern;
use super::super::tools::operands;
use super::super::tools::option;
use regex_lite::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub(super) fn detect(
    args: &[&str],
    repo: Option<&str>,
    output: &str,
    exit: i32,
) -> Option<Outcome> {
    match args {
        ["pr", "checks", flags @ ..] => checks(flags, repo, output),
        ["run", "watch" | "view", flags @ ..] => workflow(flags, repo, output),
        ["issue", action, flags @ ..] if exit == 0 => issue(action, flags, output),
        ["release", action, flags @ ..] if exit == 0 => release(action, flags, output),
        _ => None,
    }
}

fn selector<'a>(args: &[&'a str]) -> Option<&'a str> {
    let words = operands(
        args,
        &[
            "--repo",
            "-R",
            "--interval",
            "-i",
            "--json",
            "--jq",
            "-q",
            "-t",
            "--template",
            "--attempt",
            "--job",
            "-j",
        ],
    );
    let [id] = words.as_slice() else { return None };
    Some(*id)
}

fn checks(flags: &[&str], repo: Option<&str>, output: &str) -> Option<Outcome> {
    let mut counts = [0; 5];
    let mut record = |bucket: &str| {
        let i = match bucket {
            "pass" | "success" => 0,
            "fail" | "failure" => 1,
            "pending" | "in_progress" | "queued" => 2,
            "skipping" | "skipped" | "neutral" => 3,
            "cancel" | "cancelled" => 4,
            _ => return None,
        };
        counts[i] += 1;
        Some(())
    };
    if let Ok(rows) = serde_json::from_str::<Vec<Value>>(output) {
        for row in rows {
            record(
                &row.get("bucket")
                    .or_else(|| row.get("state"))?
                    .as_str()?
                    .to_ascii_lowercase(),
            )?;
        }
    } else {
        // Watch mode prints the table after every refresh. Count only the last table.
        let report = output.rsplit("Refreshing checks status").next()?;
        let mut latest = std::collections::HashMap::new();
        for line in report.lines() {
            let mut row = line.split('\t');
            if let (Some(name), Some(status), Some(_), Some(url)) =
                (row.next(), row.next(), row.next(), row.next())
            {
                latest.insert((name, url), status);
            }
        }
        for status in latest.values() {
            record(status)?;
        }
    }
    let totals = counts
        .iter()
        .zip(["passed", "failed", "pending", "skipped", "canceled"])
        .filter(|(count, _)| **count > 0)
        .map(|(count, status)| format!("{count} {status}"))
        .collect::<Vec<_>>();
    if totals.is_empty() {
        return None;
    }
    let checked = |target: Part| {
        Outcome::new(Kind::Check, "checked")
            .pr(target.clone())
            .shortened(Outcome::short_review("checked", target))
    };
    let result = match selector(flags) {
        Some(id) if id.starts_with("https://github.com/") => checked(github::target(None, id)?),
        Some(id) if id.bytes().all(|b| b.is_ascii_digit()) => {
            checked(github::target(repo, &format!("PR #{id}"))?)
        }
        _ => Outcome::new(Kind::Check, "reviewed").text("PR checks"),
    };
    Some(result.text(" (").name(&totals.join(", ")).text(")"))
}

static RUN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([✓X*]) (\S+) (.+?)(?: [\w.-]+/[\w.-]+#[0-9]+)? · ([0-9]+)$"));

fn workflow(flags: &[&str], repo: Option<&str>, output: &str) -> Option<Outcome> {
    let data = serde_json::from_str::<Value>(output).ok();
    let (name, branch, state, id, url) = if let Some(data) = data.as_ref() {
        let state = data
            .get("conclusion")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| data.get("status")?.as_str())?;
        (
            data.get("workflowName")
                .or_else(|| data.get("name"))?
                .as_str()?,
            data.get("headBranch").and_then(Value::as_str),
            state,
            data.get("databaseId")
                .and_then(Value::as_u64)
                .map(|n| n.to_string())
                .or_else(|| selector(flags).map(str::to_string)),
            data.get("url").and_then(Value::as_str),
        )
    } else {
        let found = output.lines().rev().find_map(|l| RUN.captures(l.trim()))?;
        (
            found.get(3)?.as_str(),
            Some(found.get(2)?.as_str()),
            found.get(1)?.as_str(),
            Some(found[4].to_string()),
            output
                .lines()
                .find_map(|line| line.strip_prefix("View this run on GitHub: "))
                .filter(|url| url.rsplit('/').next() == Some(&found[4])),
        )
    };
    let status = match state {
        "success" | "✓" => " completed successfully",
        "failure" | "X" => " failed",
        "cancelled" => " was canceled",
        "in_progress" | "*" => " is running",
        "queued" => " is queued",
        "skipped" => " was skipped",
        "timed_out" => " timed out",
        _ => return None,
    };
    let link = url.map(str::to_string).or_else(|| {
        Some(format!(
            "https://github.com/{}/actions/runs/{}",
            repo?,
            id.as_ref()?
        ))
    });
    let target = match link {
        Some(url) if RUN_URL.is_match(&url) => Part::Link(name.into(), url),
        _ => Part::Name(name.into()),
    };
    let short = Outcome::new(Kind::Check, "workflow")
        .part(target.clone())
        .text(if status == " completed successfully" {
            " passed"
        } else {
            status
        });
    Some(
        Outcome::new(Kind::Check, "workflow")
            .part(target)
            .text(status)
            .with(" on branch ", branch)
            .shortened(short),
    )
}

static RUN_URL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^https://github\.com/[\w.-]+/[\w.-]+/actions/runs/[0-9]+$"));
static ISSUE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^(https://github\.com/([\w.-]+/[\w.-]+)/issues/([0-9]+))(?:#issuecomment-[0-9]+)?$")
});
static RELEASE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^https://github\.com/([\w.-]+/[\w.-]+)/releases/tag/([\w./+-]+)$"));

fn issue(action: &str, flags: &[&str], output: &str) -> Option<Outcome> {
    let verb = match action {
        "create" if !flags.contains(&"-w") => "created issue",
        "comment" if !flags.contains(&"--delete-last") => "commented on issue",
        "close" => "closed issue",
        "reopen" => "reopened issue",
        "edit" => match (
            option(flags, &["--title", "-t"]),
            option(flags, &["--body", "-b", "--body-file", "-F"]),
        ) {
            (Some(_), Some(_)) => "updated the title and description of issue",
            (Some(_), _) => "updated the title of issue",
            (_, Some(_)) => "updated the description of issue",
            _ => return None,
        },
        _ => return None,
    };
    let found = output
        .lines()
        .find_map(|line| ISSUE.captures(line.trim()))?;
    Some(Outcome::new(Kind::Resource, verb).part(Part::Link(
        format!("{}#{}", &found[2], &found[3]),
        found[1].into(),
    )))
}

fn release(action: &str, flags: &[&str], output: &str) -> Option<Outcome> {
    let verb = match action {
        "create" if flags.contains(&"--draft") || flags.contains(&"-d") => "created draft release",
        "create" => "published release",
        "edit" => "updated release",
        _ => return None,
    };
    let found = output
        .lines()
        .find_map(|line| RELEASE.captures(line.trim()))?;
    Some(Outcome::new(Kind::Resource, verb).part(Part::Link(
        format!("{} {}", &found[1], &found[2]),
        found[0].into(),
    )))
}
