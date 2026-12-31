//! [ag] Match a program's diagnostics without rendering unrestricted output.
use super::Command;
use super::Outcome;
use super::status;
use crate::activity::shell::displayable;

fn safe_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 64
        && displayable(text)
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))
}

fn packages(cmd: &Command<'_>, output: &str) -> Option<Outcome> {
    let [_, "dpkg", "-l", packages @ ..] = cmd.args else {
        return None;
    };
    if packages.is_empty() || packages.len() > 6 {
        return None;
    }
    let mut lines = output.lines();
    for &package in packages {
        if !safe_name(package)
            || package.starts_with('-')
            || lines
                .next()?
                .strip_prefix("dpkg-query: no packages found matching ")?
                != package
        {
            return None;
        }
    }
    if lines.next().is_some() {
        return None;
    }
    Some(status("remote package lookup found no matches for").name(&packages.join(", ")))
}

fn validation(output: &str) -> Option<Outcome> {
    let mut errors = 0;
    for line in output.lines() {
        let issue = line.strip_prefix("ERROR: workspace ")?;
        if !issue.ends_with("must declare a depends_on array")
            && !(issue.contains(" must list ") && issue.contains(" in depends_on "))
        {
            return None;
        }
        errors += 1;
    }
    Some(
        status("found")
            .name(&errors.to_string())
            .text(if errors == 1 {
                " workspace dependency error"
            } else {
                " workspace dependency errors"
            }),
    )
}

pub(super) fn result(cmd: &Command<'_>, exit: i32, output: &str) -> Option<Outcome> {
    let first = output.lines().next()?;
    let last = output.lines().next_back()?;
    if exit == 126
        && let Some((shell, file)) = first.split_once(": permission denied: ")
        && (shell.starts_with("zsh:") || shell.starts_with("bash:"))
        && file.rsplit('/').next() == Some(cmd.program)
        && safe_name(cmd.program)
    {
        return Some(status("permission denied running").name(cmd.program));
    }
    if exit == 134
        && let Some((pid, path)) = first
            .strip_prefix("dyld[")
            .and_then(|s| s.split_once("]: Library not loaded: "))
        && pid.parse::<u32>().is_ok()
        && let Some(lib) = path.rsplit('/').next()
        && lib.ends_with(".dylib")
        && safe_name(lib)
    {
        return Some(status("could not load").name(lib));
    }
    let message = match (cmd.program, cmd.args, exit) {
        ("ssh", _, 1) => return packages(cmd, output),
        ("check-terrakube-depends.sh", _, 1) => return validation(output),
        (_, ["test-daemon", "up"], 1)
            if last == "test daemon did not become healthy"
                && output.contains("health timed out") =>
        {
            "test daemon health check timed out"
        }
        (_, [.., "app-server", "daemon", "start"], _)
            if first.starts_with("Installing daemon from CLI version ") =>
        {
            if output
                .lines()
                .any(|l| l == "Error: CLI selection outside the package directory")
            {
                "could not start the daemon with a CLI outside the package directory"
            } else {
                "tried to start the Codex daemon"
            }
        }
        (_, [.., "app-server", "daemon", "version"], 1)
            if first.starts_with("Error: failed to connect to ")
                && first.ends_with("/app-server-control.sock") =>
        {
            "could not connect to the Codex daemon to read its version"
        }
        (_, [file], _)
            if file.ends_with(".tape")
                && first.strip_prefix("File: ") == Some(*file)
                && output.lines().any(|l| l.starts_with("Rex frame ")) =>
        {
            let name = file.rsplit('/').next()?;
            if safe_name(name) {
                return Some(status("tried to record").name(name));
            }
            "tried to record a terminal session"
        }
        ("lm-semantic-search-daemon", ["sandbox", ..], _) if last == "serving. ctrl-c to stop." => {
            "semantic search sandbox began serving before the command ended"
        }
        (program, _, 1)
            if (program.ends_with(".py") || matches!(program, "python" | "python3"))
                && output
                    .lines()
                    .any(|l| l == "Traceback (most recent call last):")
                && last == "ValueError: substring not found" =>
        {
            "Python raised ValueError (substring not found)"
        }
        (_, _, 2)
            if output.lines().any(|l| l.starts_with("panic: "))
                && output
                    .lines()
                    .any(|l| l.starts_with("goroutine ") && l.ends_with(" [running]:")) =>
        {
            "Go program stopped after a panic"
        }
        (_, _, 134)
            if first.starts_with("Assertion failed: (")
                && first.contains(", function ")
                && first.contains(", file ") =>
        {
            "program stopped after an assertion failed"
        }
        (_, _, 133)
            if first.contains(".swift:")
                && first.ends_with(
                    "Fatal error: Unexpectedly found nil while unwrapping an Optional value",
                ) =>
        {
            "Swift encountered an unexpected nil value"
        }
        (_, _, 1) if first.starts_with("ext2fs: File not found by ext2_lookup (") => {
            "file lookup failed in the ext2 filesystem"
        }
        _ => return None,
    };
    Some(status(message))
}

#[cfg(test)]
mod tests {
    use crate::Part;
    use crate::attempt;

    #[test]
    fn ag_runtime_diagnostics_require_supporting_evidence() {
        for (script, code, output, expected) in [
            (
                "./check.js",
                126,
                "zsh:1: permission denied: ./check.js",
                "permission denied running",
            ),
            (
                "./example",
                134,
                "dyld[22]: Library not loaded: @rpath/libDemo.dylib",
                "could not load",
            ),
            (
                "./example",
                134,
                "Assertion failed: (ready), function init, file demo.c, line 2.",
                "program stopped after an assertion failed",
            ),
            (
                "./example",
                2,
                "panic: private detail\ngoroutine 1 [running]:",
                "Go program stopped after a panic",
            ),
            (
                "./example",
                133,
                "demo.swift:3: Fatal error: Unexpectedly found nil while unwrapping an Optional value",
                "Swift encountered an unexpected nil value",
            ),
            (
                "uv run --no-project more.py",
                1,
                "Traceback (most recent call last):\nValueError: substring not found",
                "Python raised ValueError (substring not found)",
            ),
            (
                "./example test-daemon up",
                1,
                "health timed out\ntest daemon did not become healthy",
                "test daemon health check timed out",
            ),
            (
                "./example current app-server daemon version",
                1,
                "Error: failed to connect to /tmp/app-server-control.sock",
                "could not connect to the Codex daemon to read its version",
            ),
            (
                "./example current app-server daemon start",
                -1,
                "Installing daemon from CLI version 2",
                "tried to start the Codex daemon",
            ),
            (
                "./example demo.tape",
                -1,
                "File: demo.tape\nRex frame 1: 100x50",
                "tried to record",
            ),
            (
                "lm-semantic-search-daemon sandbox --root demo",
                -1,
                "serving. ctrl-c to stop.",
                "semantic search sandbox began serving before the command ended",
            ),
            (
                "./example",
                1,
                "ext2fs: File not found by ext2_lookup (123)",
                "file lookup failed in the ext2 filesystem",
            ),
            (
                "ssh user@host dpkg -l pkg1 pkg2 2>&1",
                1,
                "dpkg-query: no packages found matching pkg1\ndpkg-query: no packages found matching pkg2",
                "remote package lookup found no matches for",
            ),
        ] {
            let result = attempt(&[script.to_owned()], code, output).unwrap();
            assert_eq!(result.verb, expected, "{script}");
            assert!(!format!("{result:?}").contains("private detail"));
        }
        let partial = attempt(
            &["ssh host dpkg -l pkg1 pkg2 2>&1".into()],
            1,
            "dpkg-query: no packages found matching pkg1",
        )
        .unwrap();
        assert_eq!(partial.verb, "tried to");
        let unknown = attempt(&["./probe".into()], 143, "").unwrap();
        assert_eq!(unknown.verb, "tried to");
    }

    #[test]
    fn ag_counts_workspace_validation_messages_without_listing_workspaces() {
        let op=attempt(&["./check-terrakube-depends.sh".into()],1,"ERROR: workspace one must declare a depends_on array\nERROR: workspace two must list one in depends_on (required by path)").unwrap();
        assert_eq!(op.parts[0], Part::Name("2".into()));
    }
}
