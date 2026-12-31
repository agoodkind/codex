//! [ag] Use the tool's own report to distinguish a failed operation from a negative result.
use super::super::Kind;
use super::super::Outcome;
use super::invocation::Command;

mod runtime; // [ag] Recognize runtime and process diagnostics.

fn status(verb: &'static str) -> Outcome {
    Outcome::new(Kind::Attempt, verb)
}

fn count(line: &str) -> Option<u64> {
    line.split_whitespace().next()?.parse().ok()
}

fn rust_tests(program: &str, exit: i32, output: &str) -> Option<Outcome> {
    let hashed = program
        .rsplit_once('-')
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
    let mut lines = output.lines();
    let started = lines.find_map(|line| {
        let text = line.strip_prefix("running ")?;
        text.strip_suffix(" tests")
            .or_else(|| text.strip_suffix(" test"))?
            .parse::<u64>()
            .ok()
    })?;
    if hashed
        && output
            .lines()
            .any(|line| line.starts_with("fatal runtime error: stack overflow"))
    {
        return Some(status("test process stopped after a stack overflow"));
    }
    let mut reports = lines.filter_map(|l| l.strip_prefix("test result: FAILED. "));
    let report = reports.next()?;
    if reports.next().is_some() {
        return hashed.then(|| status("Rust test runs reported failures"));
    }
    let (passed, rest) = report.split_once(" passed; ")?;
    let (failed, rest) = rest.split_once(" failed;")?;
    let passed = passed.parse::<u64>().ok()?;
    let failed = failed.parse::<u64>().ok().filter(|n| *n > 0)?;
    let total = passed.checked_add(failed)?;
    if !hashed {
        // A renamed binary needs a complete, consistent libtest report.
        let (ignored, rest) = rest.trim_start().split_once(" ignored; ")?;
        let (measured, rest) = rest.split_once(" measured; ")?;
        let (filtered, _) = rest.split_once(" filtered out; finished in ")?;
        filtered.parse::<u64>().ok()?;
        if exit != 101
            || total
                .checked_add(ignored.parse().ok()?)?
                .checked_add(measured.parse().ok()?)?
                != started
        {
            return None;
        }
    }
    Some(
        status("ran")
            .name(&total.to_string())
            .text(if total == 1 { " test (" } else { " tests (" })
            .name(&passed.to_string())
            .text(" passed, ")
            .name(&failed.to_string())
            .text(" failed)"),
    )
}

fn python(tool: &'static str, output: &str) -> Option<Outcome> {
    let mut summaries = output.lines().filter_map(|line| {
        let text = if tool == "basedpyright" {
            line
        } else {
            line.strip_prefix("Found ")?
        };
        let (n, tail) = text.split_once(' ')?;
        if !matches!(
            tail.split_whitespace().next()?.trim_end_matches([',', '.']),
            "error" | "errors"
        ) {
            return None;
        }
        let errors = n.parse::<u64>().ok().filter(|n| *n > 0)?;
        let remaining = tail.split_once(" fixed, ").and_then(|(_, s)| count(s));
        Some((errors, remaining))
    });
    let (errors, remaining) = summaries.next()?;
    if summaries.next().is_some() {
        return None;
    }
    let mut result = status(tool)
        .text("found ")
        .name(&errors.to_string())
        .text(if errors == 1 { " error" } else { " errors" });
    if let Some(left) = remaining {
        result = result
            .text(" (")
            .name(&left.to_string())
            .text(" remaining)");
    }
    Some(result)
}

fn swift(output: &str) -> Option<Outcome> {
    for line in output.lines().rev() {
        if let Some((_, report)) = line.split_once("Test run with ")
            && let Some((_, tail)) = report.split_once(" failed after ")
            && let Some((_, issues)) = tail.split_once(" with ")
            && matches!(report.split_whitespace().nth(1), Some("test" | "tests"))
            && matches!(issues.split_whitespace().nth(1), Some("issue." | "issues."))
        {
            let total = count(report)?;
            let issues = count(issues)?;
            return Some(
                status("ran")
                    .name(&total.to_string())
                    .text(if total == 1 {
                        " Swift test ("
                    } else {
                        " Swift tests ("
                    })
                    .name(&issues.to_string())
                    .text(if issues == 1 { " issue)" } else { " issues)" }),
            );
        }
        if line.starts_with("error: emit-module command failed")
            || line.starts_with("error: SwiftCompile ")
        {
            return Some(status("Swift compilation failed"));
        }
    }
    None
}

pub(super) fn result(cmd: &Command<'_>, exit: i32, output: &str) -> Option<Outcome> {
    let output = output.trim();
    let first = output.lines().next()?.trim_start_matches("✗ ");
    let label = match (cmd.program, cmd.args) {
        ("prlctl", ["exec", ..]) if first.starts_with("Unable to open new session in this") => {
            "could not open a Parallels VM session"
        }
        ("docker", ["exec" | "run", ..])
            if first.contains("Cannot connect to the Docker daemon") =>
        {
            "could not connect to Docker"
        }
        ("ssh", _) if first.starts_with("ssh: Could not resolve hostname") => {
            "could not resolve the SSH host"
        }
        ("ssh", _) if first.contains("Permission denied (publickey") => "SSH authentication failed",
        ("gh", ["stack", "init", ..])
            if first == "finding current branch: git: not on any branch" =>
        {
            "could not initialize a stack from a detached HEAD"
        }
        ("gh", ["stack", "init", ..])
            if first.starts_with("current branch ")
                && first.contains("is already part of a stack") =>
        {
            "current branch already belongs to a stack"
        }
        ("gh", ["stack", "push" | "top", ..])
            if first.starts_with("another process is currently editing the stack") =>
        {
            "another process is editing the stack"
        }
        ("gh", ["stack", "rebase", ..])
            if output.lines().any(|l| {
                l.starts_with("Conflicted files:") || l.contains("Resolve conflicts on ")
            }) =>
        {
            "stack rebase stopped on conflicts"
        }
        ("gh", ["run", "list", ..])
            if first.starts_with("could not resolve to a unique workflow") =>
        {
            "multiple workflows match the requested name"
        }
        ("gh", ["run", "view", ..])
            if first.starts_with("run ") && first.contains(" is still in progress") =>
        {
            "workflow run is still in progress"
        }
        ("gh", ["run", "view", ..]) if first.starts_with("Unknown JSON field:") => {
            "GitHub CLI did not recognize a requested field"
        }
        ("tmux", _) if first.starts_with("no server running on ") => "tmux server is not running",
        ("tmux", _) if first.starts_with("error connecting to ") => "could not connect to tmux",
        ("tmux", _) if first.starts_with("can't find window:") => "tmux could not find the window",
        ("tmux", _) if first.starts_with("can't specify pane here") => {
            "tmux rejected the pane option"
        }
        ("launchctl", ["print", ..])
            if output
                .lines()
                .any(|s| s.starts_with("Could not find service ")) =>
        {
            "macOS could not find the service"
        }
        ("swift", ["test", ..]) => return swift(output),
        ("mypy", _) => return python("mypy", output),
        ("basedpyright", _) => return python("basedpyright", output),
        ("ruff", ["check", ..]) => return python("Ruff", output),
        _ => {
            return rust_tests(cmd.program, exit, output)
                .or_else(|| runtime::result(cmd, exit, output));
        }
    };
    Some(status(label))
}

#[cfg(test)]
mod tests {
    use super::super::super::Part;
    use super::super::attempt;

    #[test]
    fn ag_interpret_only_the_invoked_tools_report() {
        for (script, output, verb) in [
            (
                "gh stack init",
                "✗ finding current branch: git: not on any branch",
                "could not initialize a stack from a detached HEAD",
            ),
            (
                "gh run list --workflow Checks",
                "could not resolve to a unique workflow",
                "multiple workflows match the requested name",
            ),
            (
                "tmux -L demo list-sessions",
                "no server running on /private/tmp/server",
                "tmux server is not running",
            ),
            (
                "launchctl print gui/501/demo",
                "Bad request.\nCould not find service demo",
                "macOS could not find the service",
            ),
            (
                "swift test",
                "Test run with 2 tests in 1 suite failed after 1 second with 1 issue.",
                "ran",
            ),
            (
                "env MODE=quiet uv run --project . --locked --group dev ruff check .",
                "Found 3 errors.",
                "Ruff",
            ),
        ] {
            let result = attempt(&[script.into()], 1, output).unwrap();
            assert_eq!(result.verb, verb);
            assert_ne!(
                attempt(&["custom-tool".into()], 1, output).unwrap().verb,
                verb
            );
        }
    }

    #[test]
    fn ag_renamed_test_binary_needs_consistent_counts() {
        let command = ["env MODE=test ./suite".into()];
        let output = "running 3 tests\ntest result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 8 filtered out; finished in 0.1s";
        let result = attempt(&command, 101, output).unwrap();
        assert_eq!(result.parts[0], Part::Name("2".into()));
        for invalid in [
            output.replace("running 3", "running 4"),
            output.replace(" ignored;", " skipped;"),
        ] {
            assert_eq!(attempt(&command, 101, &invalid).unwrap().verb, "tried to");
        }
        assert_eq!(attempt(&command, 1, output).unwrap().verb, "tried to");
    }

    #[test]
    fn ag_check_test_binary_output_before_reporting_counts() {
        let command = ["env TEST=1 /build/out/codex_tui-1234567890abcdef --exact example".into()];
        let result = attempt(
            &command,
            101,
            "running 4 tests\ntest result: FAILED. 3 passed; 1 failed; 0 ignored",
        )
        .unwrap();
        assert_eq!(result.parts[0], Part::Name("4".into()));
        let overflow = attempt(
            &command,
            134,
            "running 4 tests\nfatal runtime error: stack overflow, aborting",
        )
        .unwrap();
        assert_eq!(overflow.verb, "test process stopped after a stack overflow");
        assert_eq!(
            attempt(&command, 101, "test result: FAILED. 3 passed; 1 failed;")
                .unwrap()
                .verb,
            "tried to"
        );
    }
}
