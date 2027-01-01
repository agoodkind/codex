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

mod rust; // [ag]
use rust::rust_tests;

mod python; // [ag]
use python::python;

mod swift; // [ag]
use swift::swift;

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
