use super::*;

pub(super) fn intent(argv: &[&str]) -> Option<Outcome> {
    let (program, args) = argv.split_first()?;
    let program = program.rsplit('/').next()?;
    let mut result = Outcome::new(Kind::Attempt, "tried to");
    if let Some(specific) = failures::operation(program, args) {
        return Some(specific);
    }
    if let Some(action) = describe(argv, 0) {
        let (verb, rest) = action.verb.split_once(' ').unwrap_or((action.verb, ""));
        let base = match verb {
            "read"
                if matches!(
                    action.parts.as_slice(),
                    [_, super::super::Part::Text(" at "), ..]
                ) =>
            {
                "view"
            }
            "read" => "read",
            "viewed" => "view",
            "listed" => "list",
            "checked" => "check",
            "ran" => "run",
            "resolved" => "resolve",
            "staged" => "stage",
            "restored" => "restore",
            "fetched" => "fetch",
            "pruned" => "prune",
            "compared" => "compare",
            "sent" => "send",
            "closed" => "close",
            "created" => "create",
            "inspected" => "inspect",
            "counted" => "count",
            "searched" => "search",
            "copied" => "copy",
            "moved" => "move",
            "linked" => "link",
            "removed" => "remove",
            "filtered" => "filter",
            "looked" => "look",
            "processed" => "process",
            _ => return None,
        };
        result = result.text(base);
        if !rest.is_empty() {
            result = result.text(" ").text(rest)
        }
        if !action.parts.is_empty() {
            result = result.text(" ")
        }
        result.parts.extend(action.parts);
    } else {
        result = match (program, args) {
            ("gh", ["pr", "create", ..]) => result.text("create a pull request"),
            ("gh", ["pr", "edit", ..]) => result.text("edit a pull request"),
            ("gh", ["pr", "view", ..]) => result.text("view a pull request"),
            ("git", ["commit", ..]) => result.text("commit changes"),
            ("git", ["push", ..]) => result.text("push changes"),
            ("git", ["switch", name]) if identifier(name) => {
                result.text("switch to branch ").name(name)
            }
            ("git", ["worktree", "add", ..]) => result.text("create a worktree"),
            _ if identifier(program) => result.text("run ").name(program),
            _ => return None,
        };
    }
    Some(result)
}

pub(super) fn targets(paths: &[&str], noun: &str) -> Option<String> {
    let (first, rest) = paths.split_first()?;
    let name = first.trim_end_matches('/').rsplit('/').next()?;
    match rest.len() {
        0 => Some(name.to_owned()),
        1 => Some(format!("{name} and 1 other {noun}")),
        n => Some(format!("{name} and {n} other {noun}s")),
    }
}

pub(super) fn downloads(mut args: &[&str]) -> Option<Outcome> {
    let mut paths = Vec::new();
    let mut urls = 0;
    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match *arg {
            "-o" | "--output" => {
                let (path, rest) = args.split_first()?;
                if !identifier(path) || path.starts_with('-') || *path == "/dev/null" {
                    return None;
                }
                paths.push(*path);
                args = rest;
            }
            "-w" | "--write-out" => args = args.get(1..)?,
            s if s.starts_with('-')
                && s.len() > 1
                && s[1..].chars().all(|c| "fsSL".contains(c)) => {}
            s if (s.starts_with("https://") || s.starts_with("http://"))
                && !s.contains(['{', '[']) =>
            {
                urls += 1
            }
            _ => return None,
        }
    }
    if urls != paths.len() {
        return None;
    }
    Some(read("downloaded").name(&targets(&paths, "file")?))
}

pub(super) fn date(args: &[&str]) -> Option<Outcome> {
    let (zone, args) = match args {
        ["-u" | "--utc", rest @ ..] => ("UTC", rest),
        _ => ("local", args),
    };
    let target = match args {
        ["+%T" | "+%H:%M:%S" | "+%H:%M" | "+%R" | "+%H:%M:%S %Z"] => "time",
        ["+%F" | "+%Y-%m-%d"] => "date",
        [] | ["+%F %T" | "+%Y-%m-%d %H:%M:%S" | "+%Y-%m-%d %H:%M:%S %Z"] => "date and time",
        _ => return None,
    };
    Some(read("checked").name(&format!("{zone} {target}")))
}

pub(super) fn nested(args: &[&str], depth: u8) -> Option<Outcome> {
    if let [script] = args {
        let argv = words(script)?;
        describe(
            &argv.iter().map(String::as_str).collect::<Vec<_>>(),
            depth + 1,
        )
    } else {
        describe(args, depth + 1)
    }
}
