use super::*;
fn repo(s: &str) -> bool {
    s.split('/').count() == 2 && s.split('/').all(identifier)
}
fn api(mut args: &[&str]) -> Option<Outcome> {
    let mut endpoint = None;
    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match *arg {
            "-X" | "--method" if args.first() == Some(&"GET") => args = &args[1..],
            "--method=GET" | "-XGET" | "--paginate" | "--slurp" | "--silent" | "--include" => {}
            "-q" | "--jq" | "-H" | "--header" | "-t" | "--template" | "--cache" | "--hostname" => {
                args = args.get(1..)?
            }
            s if s.starts_with("--jq=") => {}
            s if !s.starts_with('-') && endpoint.is_none() => endpoint = Some(s),
            _ => return None,
        }
    }
    let mut path = endpoint?
        .trim_start_matches('/')
        .split('?')
        .next()?
        .split('/');
    if path.next()? != "repos" {
        return None;
    }
    let target = format!("{}/{}", path.next()?, path.next()?);
    if !repo(&target) {
        return None;
    }
    let resource = match path.next()? {
        "actions" => "workflow activity",
        "pulls" => "pull requests",
        "issues" => "issues",
        "releases" => "releases",
        "tags" => "tags",
        "contents" => "repository contents",
        "commits" => "commits",
        "rulesets" => "rulesets",
        "rules" => "branch rules",
        "environments" => "environments",
        "check-runs" => "checks",
        "branches" => "branches",
        _ => return None,
    };
    let mut result = read("viewed").text(resource).text(" for ").name(&target);
    for segment in path.take(3) {
        if segment.parse::<u64>().is_ok() {
            result = result.text(" #").name(segment);
            break;
        }
    }
    Some(result)
}

pub(super) fn label(args: &[&str]) -> Option<Outcome> {
    if let ["api", rest @ ..] = args {
        return api(rest);
    }
    let repo = option(args, &["--repo", "-R"]).filter(|r| repo(r));
    let words = operands(
        args,
        &[
            "--repo",
            "-R",
            "--json",
            "--jq",
            "-q",
            "--template",
            "-t",
            "--limit",
            "-L",
            "--state",
            "--branch",
            "--workflow",
        ],
    );
    let [resource, op, rest @ ..] = words.as_slice() else {
        return None;
    };
    let verb = match (*resource, *op) {
        ("release", "list") => "viewed releases",
        ("release", "view") => "viewed release",
        ("search", "prs") => return Some(read("searched PRs")),
        ("pr", "list") => "listed pull requests",
        ("pr", "diff") => "viewed pull request diff",
        ("issue", "list") => "listed issues",
        ("issue", "view") => "viewed issue",
        ("repo", "view") => "viewed repository",
        ("ruleset", "check") => "checked branch rules",
        ("run", "list") => "listed workflow runs",
        ("run", "view") => "viewed workflow run",
        ("workflow", "list") => "listed workflows",
        ("workflow", "view") => "viewed workflow",
        ("stack", "view") => "viewed pull request stack",
        _ => return None,
    };
    let mut result = read(verb);
    if *op != "list"
        && let Some(id) = rest.first()
        && identifier(id)
    {
        result = result.name(id)
    }
    let join = if result.parts.is_empty() {
        "for "
    } else {
        " for "
    };
    let result = result.with(join, repo);
    let brief = match (*resource, *op, rest) {
        ("pr", "diff", [id]) if id.parse::<u64>().is_ok() => {
            read("diffed PR").name(&format!("#{id}"))
        }
        ("run", "list", _) => {
            let Some(workflow) = option(args, &["--workflow", "-w"]).filter(|w| identifier(w))
            else {
                return Some(result);
            };
            read("listed")
                .name(workflow.trim_end_matches(".yml"))
                .text(" runs")
        }
        ("ruleset", "check", [branch]) if identifier(branch) => {
            read("checked").name(branch).text(" rules")
        }
        _ => return Some(result),
    };
    Some(result.shortened(brief.with(" for ", repo)))
}
