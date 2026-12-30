//! Read review and workflow confirmations without looking up the current repository.
use super::Kind;
use super::Outcome;
use super::Part;
use super::github;
use super::pattern;
use super::tools::option;
use regex_lite::Regex;
use serde_json::Value;
use std::sync::LazyLock;

mod activity; // [ag] Interpret GitHub checks, workflow runs, issues, and releases.

fn gh_args<'a, 'b>(args: &'b [&'a str]) -> &'b [&'a str] {
    match args {
        ["-R" | "--repo", _, rest @ ..] => rest,
        [flag, rest @ ..] if flag.starts_with("--repo=") => rest,
        _ => args,
    }
}

pub(super) fn pending(program: &str, args: &[&str], exit: i32) -> bool {
    program == "gh" && exit == 8 && matches!(gh_args(args), ["pr", "checks", ..])
}

pub(super) fn detect(
    program: &str,
    args: &[&str],
    output: &str,
    exit: i32,
) -> Option<Vec<Outcome>> {
    let repo = option(args, &["-R", "--repo"]);
    let args = if program == "gh" { gh_args(args) } else { args };
    let mut results = Vec::new();
    let mut add = |result: Outcome| {
        if !results.contains(&result) {
            results.push(result);
        }
    };
    match (program, args) {
        ("gh", ["stack", action @ ("submit" | "link" | "merge"), ..]) => {
            for line in output.lines() {
                let line = line.trim();
                let line = line
                    .strip_prefix("✓ ")
                    .or_else(|| line.strip_prefix("⚠ "))
                    .unwrap_or(line);
                if let Some(result) = stack(action, repo, line) {
                    add(result);
                }
            }
        }
        ("gt", ["submit", ..] | ["stack", "submit", ..] | ["ss", ..]) => {
            for line in output.lines() {
                if let Some(result) = graphite(line.trim()) {
                    add(result);
                }
            }
        }
        ("glab", ["mr", action, flags @ ..]) if exit == 0 => {
            if let Some(result) = gitlab(action, flags, output) {
                add(result);
            }
        }
        ("gh", ["api", flags @ ..]) if exit == 0 => {
            if let Some(result) = api(flags, output) {
                add(result);
            }
        }
        ("gh", ["pr", action, ..]) if *action != "checks" => return None,
        ("gh", _) => {
            if let Some(result) = activity::detect(args, repo, output, exit) {
                add(result);
            }
        }
        _ => {}
    }
    Some(results)
}

static STACK_PR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(Created PR|Updated base branch for PR|Marked PR|Disabled auto-merge for PR) #([1-9][0-9]*)(?: \((https://github\.com/[\w.-]+/[\w.-]+/pull/[0-9]+)\))? (.+)$",
    )
});

static MERGE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(Merged|Added) (#[1-9][0-9]*(?:, #[1-9][0-9]*)*) (into|to the merge queue for) (\S+)(?: \([0-9a-fA-F]{1,40}\))?$",
    )
});

fn stack(action: &str, repo: Option<&str>, line: &str) -> Option<Outcome> {
    if action == "merge" {
        let found = MERGE.captures(line)?;
        let (verb, prep) = match (&found[1], &found[3]) {
            ("Merged", "into") => ("merged", " into "),
            ("Added", "to the merge queue for") => ("added", " to the merge queue for "),
            _ => return None,
        };
        let numbers = found[2].split(", ").collect::<Vec<_>>();
        let mut result =
            Outcome::new(Kind::Review, verb).text(if numbers.len() > 1 { "PRs " } else { "PR " });
        for (index, number) in numbers.iter().enumerate() {
            if index > 0 {
                result = result.text(if index + 1 == numbers.len() {
                    " and "
                } else {
                    ", "
                });
            }
            result = result.part(github::target(repo, &format!("PR {number}"))?);
        }
        return Some(result.text(prep).name(&found[4]));
    }
    let found = STACK_PR.captures(line)?;
    let number = &found[2];
    if let Some(url) = found.get(3)
        && url.as_str().rsplit('/').next()? != number
    {
        return None;
    }
    let target = github::target(
        repo,
        found
            .get(3)
            .map_or(&format!("PR #{number}"), |url| url.as_str()),
    )?;
    let detail = &found[4];
    match &found[1] {
        "Created PR" => {
            let source = detail.strip_prefix("for ")?;
            let (source, base) = match source.split_once(" (base: ") {
                Some((source, base)) => (source, Some(base.strip_suffix(')')?)),
                None => (source, None),
            };
            if source.contains(char::is_whitespace)
                || base.is_some_and(|b| b.contains(char::is_whitespace))
            {
                return None;
            }
            Some(
                Outcome::new(Kind::NewReview, "created")
                    .pr(target)
                    .text(" from branch ")
                    .name(source)
                    .with(" into branch ", base),
            )
        }
        "Updated base branch for PR" => {
            let base = detail.strip_prefix("to ")?;
            if base.contains(char::is_whitespace) {
                return None;
            }
            Some(
                Outcome::new(Kind::Review, "changed the base branch of")
                    .pr(target)
                    .text(" to ")
                    .name(base),
            )
        }
        "Marked PR" if detail == "as ready for review" => Some(
            Outcome::new(Kind::Review, "marked")
                .pr(target)
                .text(" ready for review"),
        ),
        "Disabled auto-merge for PR" if detail == "(incompatible with stacked PRs)" => {
            Some(Outcome::new(Kind::Review, "disabled auto-merge for").pr(target))
        }
        _ => None,
    }
}

static GRAPHITE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(\S+): https://(?:app\.graphite\.(?:dev|com)/github/pr/|github\.com/)([\w.-]+/[\w.-]+)/(?:pull/)?([0-9]+)(?:/[^ ]*)? \((created|updated)\)$",
    )
});

fn graphite(line: &str) -> Option<Outcome> {
    let found = GRAPHITE.captures(line)?;
    let target = github::target(Some(&found[2]), &format!("PR #{}", &found[3]))?;
    match &found[4] {
        "created" => Some(
            Outcome::new(Kind::NewReview, "created")
                .pr(target)
                .text(" from branch ")
                .name(&found[1]),
        ),
        "updated" => Some(
            Outcome::new(Kind::Review, "updated")
                .pr(target)
                .text(" from branch ")
                .name(&found[1]),
        ),
        _ => None,
    }
}

static MR: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^(https://gitlab\.com/([\w.-]+(?:/[\w.-]+)+)/-/merge_requests/([1-9][0-9]*))(?:#note_[0-9]+)?$",
    )
});

fn gitlab(action: &str, flags: &[&str], output: &str) -> Option<Outcome> {
    let found = output.lines().find_map(|l| MR.captures(l.trim()))?;
    let target = Part::Link(format!("{}!{}", &found[2], &found[3]), found[1].to_string());
    let (kind, verb) = match action {
        "create" if !flags.contains(&"-w") => (Kind::NewReview, "created"),
        "merge"
            if output.lines().any(|l| {
                l.contains("Merged merge request") || l.contains("Merge request merged")
            }) =>
        {
            (Kind::Review, "merged")
        }
        "update" => (
            Kind::Review,
            match (
                option(flags, &["-t", "--title"]),
                option(flags, &["-d", "--description"]),
            ) {
                (Some(_), Some(_)) => "updated the title and description of",
                (Some(_), _) => "updated the title of",
                (_, Some(_)) => "updated the description of",
                _ => return None,
            },
        ),
        "close" => (Kind::Review, "closed"),
        "reopen" => (Kind::Review, "reopened"),
        "note" => (Kind::Review, "added a comment to"),
        _ => return None,
    };
    let mut result = Outcome::new(kind, verb).text("MR ").part(target);
    if action == "create" {
        result = result
            .with(" from branch ", option(flags, &["-s", "--source-branch"]))
            .with(" into branch ", option(flags, &["-b", "--target-branch"]));
    }
    Some(result)
}

fn api(args: &[&str], output: &str) -> Option<Outcome> {
    if args.iter().any(|a| {
        matches!(*a, "--jq" | "-q" | "--template" | "-t" | "--hostname")
            || a.starts_with("--hostname=")
    }) {
        return None;
    }
    let path = args
        .iter()
        .find_map(|a| a.trim_start_matches('/').strip_prefix("repos/"))?;
    let fields = path.split('/').collect::<Vec<_>>();
    let [owner, repo, "pulls", tail @ ..] = fields.as_slice() else {
        return None;
    };
    let method = option(args, &["-X", "--method"]).or_else(|| {
        args.iter()
            .any(|a| matches!(*a, "-f" | "-F" | "--field" | "--raw-field" | "--input"))
            .then_some("POST")
    })?;
    let data: Value = serde_json::from_str(output).ok()?;
    if method == "PUT"
        && let [number, "merge"] = tail
        && data.get("merged")?.as_bool()?
    {
        return Some(Outcome::new(Kind::Review, "merged").pr(github::target(
            Some(&format!("{owner}/{repo}")),
            &format!("PR #{number}"),
        )?));
    }
    let number = data.get("number")?.as_u64()?.to_string();
    let url = data.get("html_url")?.as_str()?;
    if url != format!("https://github.com/{owner}/{repo}/pull/{number}") {
        return None;
    }
    let target = github::target(None, url)?;
    match (method, tail) {
        ("POST", []) => Some(
            Outcome::new(Kind::NewReview, "created")
                .pr(target)
                .with(
                    " from branch ",
                    data.pointer("/head/ref").and_then(Value::as_str),
                )
                .with(
                    " into branch ",
                    data.pointer("/base/ref").and_then(Value::as_str),
                ),
        ),
        ("PATCH", [n]) if *n == number => {
            let mut flags = vec!["pr", "edit"];
            for pair in args.windows(2) {
                if !matches!(pair[0], "-f" | "-F" | "--field" | "--raw-field") {
                    continue;
                }
                let (key, value) = pair[1].split_once('=')?;
                match key {
                    "title" => flags.extend(["--title", ""]),
                    "body" => flags.extend(["--body", ""]),
                    "base" if data.pointer("/base/ref")?.as_str()? == value => {
                        flags.extend(["--base", value])
                    }
                    "state" if value == "closed" && data.get("state")? == "closed" => {
                        return Some(Outcome::new(Kind::Review, "closed").pr(target));
                    }
                    _ => {}
                }
            }
            github::parse(&flags)?.outcome(url, None, &super::Turn::default())
        }
        _ => None,
    }
}
