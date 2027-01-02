//! Match the executable before reading any command-specific output.
use super::Kind;
use super::Outcome;
use super::PlainLine;
use super::builds;
use super::git_args;
use super::infrastructure;
use super::pattern;
use super::reviews;
use regex_lite::Regex;
use std::sync::LazyLock;

const PROGRAMS: &[&str] = &[
    "rg",
    "git",
    "gh",
    "gt",
    "glab",
    "cargo",
    "go",
    "npm",
    "pnpm",
    "yarn",
    "bun",
    "swift",
    "pytest",
    "python",
    "python3",
    "make",
    "just",
    "docker",
    "kubectl",
    "tofu",
    "terraform",
];

pub(super) fn might_match(script: &str) -> bool {
    PROGRAMS.iter().any(|program| script.contains(program))
}

pub(super) fn option<'a>(args: &[&'a str], flags: &[&str]) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, word)| {
        if flags.contains(word) {
            args.get(i + 1).copied()
        } else {
            word.split_once('=')
                .filter(|(key, _)| flags.contains(key))
                .map(|(_, value)| value)
        }
    })
}

pub(super) fn operands<'a>(args: &[&'a str], values: &[&str]) -> Vec<&'a str> {
    let mut iter = args.iter().copied();
    let mut words = Vec::new();
    while let Some(word) = iter.next() {
        if word == "--" {
            words.extend(iter);
            break;
        }
        if values.contains(&word) {
            iter.next();
        } else if !word.starts_with('-') {
            words.push(word);
        }
    }
    words
}

pub(super) fn identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("://")
        && !name.contains('@')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "._-/:+".contains(c))
}

// gh-stack prints the URL inside an OSC 8 hyperlink on interactive terminals.
static PR_LINK: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\x1b]8;[^\x07\x1b;]*;(https://github\.com/[\w.-]+/[\w.-]+/pull/[0-9]+)(?:\x07|\x1b\\)(#[0-9]+)\x1b]8;;(?:\x07|\x1b\\)",
    )
});

pub(super) fn detect(
    program: &str,
    args: &[&str],
    output: &str,
    exit: i32,
    plain_line: PlainLine,
) -> Option<Vec<Outcome>> {
    let program = program.rsplit(['/', '\\']).next()?.trim_end_matches(".exe");
    if !PROGRAMS.contains(&program) {
        return Some(Vec::new());
    }
    if program == "rg" {
        return Some(
            super::activity::ripgrep::detect(args, exit, output)
                .into_iter()
                .collect(),
        );
    }
    if program != "make"
        && args.iter().any(|w| {
            matches!(
                *w,
                "--dry-run" | "--help" | "-h" | "--preview" | "--web" | "--version"
            ) || w.starts_with("--dry-run=")
        })
    {
        return Some(Vec::new());
    }
    let args = match program {
        "git" => {
            let args = git_args(args)?;
            if !matches!(
                args.first(),
                Some(&("branch" | "switch" | "checkout" | "worktree"))
            ) {
                return None;
            }
            args
        }
        "gh" if matches!(args, ["pr", action, ..] if *action != "checks") => return None,
        _ => args,
    };
    let clean;
    let output = if output.contains('\x1b') || output.contains('\r') {
        let linked = PR_LINK.replace_all(output, "$2 ($1)");
        clean = linked
            .lines()
            .map(plain_line)
            .map(|line| line.trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        &clean
    } else {
        output
    };
    let mut results = match program {
        "make" => {
            return Some(
                super::make::summary(args, Some((output, exit)))
                    .into_iter()
                    .collect(),
            );
        }
        "git" if exit == 0 => branch(args, output).into_iter().collect(),
        "gh" | "gt" | "glab" => reviews::detect(program, args, output, exit)?,
        "docker" | "kubectl" | "terraform" | "tofu" => {
            infrastructure::detect(program, args, output, exit)
        }
        _ => builds::detect(program, args, output, exit)
            .into_iter()
            .collect(),
    };
    if reviews::pending(program, args, exit)
        || (exit == 2
            && matches!(program, "terraform" | "tofu")
            && args.contains(&"plan")
            && args.contains(&"-detailed-exitcode"))
    {
        for op in &mut results {
            op.kind = Kind::Observation;
        }
    } else if !results.is_empty() && exit != 0 {
        let label = match args {
            ["stack", "submit", ..] if program == "gh" => "stack submission failed",
            _ => "command failed",
        };
        results.push(
            Outcome::new(Kind::Failure, label)
                .text("(exit ")
                .name(&exit.to_string())
                .text(")"),
        );
    }
    Some(results)
}

fn branch(args: &[&str], output: &str) -> Option<Outcome> {
    let (op, args) = args.split_first()?;
    let lines = || output.lines().map(str::trim);
    match *op {
        "switch" | "checkout" => {
            for line in lines() {
                for (prefix, verb) in [
                    (
                        "Switched to a new branch '",
                        "created and switched to branch",
                    ),
                    ("Switched to branch '", "switched to branch"),
                ] {
                    if let Some(name) = line.strip_prefix(prefix).and_then(|s| s.strip_suffix('\''))
                    {
                        return Some(Outcome::new(Kind::Branch, verb).name(name));
                    }
                }
            }
            None
        }
        "branch" => {
            let names = operands(args, &[]);
            match names.as_slice() {
                [from, to] if args.iter().any(|w| matches!(*w, "-m" | "-M" | "--move")) => Some(
                    Outcome::new(Kind::Branch, "renamed branch")
                        .name(from)
                        .text(" to ")
                        .name(to),
                ),
                [name]
                    if args.iter().any(|w| matches!(*w, "-d" | "-D" | "--delete"))
                        && lines().any(|l| l.starts_with(&format!("Deleted branch {name} ("))) =>
                {
                    Some(Outcome::new(Kind::Branch, "deleted branch").name(name))
                }
                [name, ..] if !args.iter().any(|w| w.starts_with('-')) && output.is_empty() => {
                    Some(Outcome::new(Kind::Branch, "created branch").name(name))
                }
                _ => None,
            }
        }
        "worktree" => {
            let (action, args) = args.split_first()?;
            let paths = operands(args, &["-b", "-B", "--reason", "--orphan"]);
            let path = paths.first()?;
            match *action {
                "add" if !args.contains(&"--no-checkout") => {
                    let branch = lines().find_map(|l| {
                        let detail = l.strip_prefix("Preparing worktree (")?.strip_suffix("')")?;
                        detail
                            .strip_prefix("new branch '")
                            .or_else(|| detail.strip_prefix("checking out '"))
                    });
                    Some(
                        Outcome::new(Kind::Branch, "created worktree")
                            .directory(path)
                            .with(" for branch ", branch),
                    )
                }
                "remove" => Some(Outcome::new(Kind::Branch, "removed worktree").directory(path)),
                "move" => Some(
                    Outcome::new(Kind::Branch, "moved worktree")
                        .directory(path)
                        .text(" to ")
                        .directory(paths.get(1)?),
                ),
                _ => None,
            }
        }
        _ => None,
    }
}
