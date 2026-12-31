//! [ag] Interpret nonzero results without copying arbitrary diagnostic text into headings.
use super::super::Part;
use super::*;

pub(super) fn label(argv: &[&str], exit: i32, output: &str) -> Option<Outcome> {
    let (program, args) = argv.split_first()?;
    let program = program.rsplit('/').next()?;
    let output = output.trim();
    let result = |verb| Outcome::new(Kind::Observation, verb);
    let args = if program == "git" {
        git_args(args)?
    } else {
        args
    };
    let status = match (program, args, exit) {
        ("rg" | "grep" | "git", _, 1)
            if output.is_empty() && (program != "git" || args.first() == Some(&"grep")) =>
        {
            if args.contains(&"--files") {
                "found no files"
            } else {
                "found no matches"
            }
        }
        ("pgrep", _, 1) if output.is_empty() => "found no matching processes",
        ("lsof", _, 1) if output.is_empty() => "found no matching open files",
        ("printenv", [_], 1) if output.is_empty() => "environment variable is unset",
        ("which", _, 1) => "could not locate executable",
        ("diff" | "cmp", _, 1) => "files differ",
        ("git", ["diff", flags @ ..], 1)
            if flags.contains(&"--exit-code") || flags.contains(&"--quiet") =>
        {
            "found differences"
        }
        ("git", ["merge-base", "--is-ancestor", a, b], 1)
            if output.is_empty() && identifier(a) && identifier(b) =>
        {
            return Some(
                result("checked ancestry:")
                    .name(a)
                    .text(" is not an ancestor of ")
                    .name(b),
            );
        }
        ("gh", ["pr", "view", ..], 1) if output.starts_with("no pull requests found") => {
            let branch = output
                .lines()
                .next()?
                .strip_prefix("no pull requests found for branch \"")
                .and_then(|s| s.strip_suffix('"'))
                .filter(|s| identifier(s));
            let heading = match branch {
                Some(name) => read("checked PR for").name(name),
                None => read("").text("gh pr view"),
            };
            return Some(result("found no matching pull request").shortened(heading));
        }
        ("gh", ["pr", "checks", ..], 8) => "pull request checks pending",
        ("gh", ["pr", "checks", ..], 1) if output.starts_with("no checks reported") => {
            "GitHub reported no checks"
        }
        (_, _, 130) => return Some(Outcome::new(Kind::Attempt, "interrupted")),
        _ => "",
    };
    if !status.is_empty() {
        let detail = result(status);
        if program == "which"
            && !args.is_empty()
            && args
                .iter()
                .all(|arg| identifier(arg) && !arg.starts_with('-'))
        {
            return Some(detail.shortened(read("checked").name(&args.join(", "))));
        }
        let action = match status {
            "found no files" | "found no matches" => "searched files",
            "found no matching processes" => "checked processes",
            "found no matching open files" => "checked open files",
            "environment variable is unset" => "checked environment variable",
            "could not locate executable" => "checked executable",
            "files differ" | "found differences" => "compared files",
            "pull request checks pending" | "GitHub reported no checks" => "checked CI",
            _ => return Some(detail),
        };
        return Some(detail.shortened(read(action)));
    }
    let mut action = super::intent(argv)?;
    if let Some(reason) = diagnostic(program, exit, output) {
        action
            .parts
            .extend([Part::Text(" ("), Part::Text(reason), Part::Text(", exit ")]);
    } else {
        action.parts.push(Part::Text(" (exit "));
    }
    Some(action.name(&exit.to_string()).text(")"))
}

pub(super) fn operation(program: &str, args: &[&str]) -> Option<Outcome> {
    let attempt = Outcome::new(Kind::Attempt, "tried to");
    let action = match (program, args) {
        ("ls" | "stat" | "du" | "rmdir", flags)
            if !flags.is_empty()
                && flags[..flags.len() - 1].iter().all(|s| s.starts_with('-'))
                && flags
                    .last()
                    .is_some_and(|s| !s.starts_with('-') && identifier(s)) =>
        {
            let target = flags.last()?;
            let verb = match program {
                "ls" => "list ",
                "du" => "measure disk usage for ",
                "rmdir" => "remove directory ",
                _ => "inspect ",
            };
            return Some(attempt.text(verb).name(target));
        }
        ("gh", ["pr", op, id, ..])
            if id.parse::<u64>().is_ok()
                && matches!(*op, "view" | "checks" | "edit" | "merge" | "diff") =>
        {
            let verb = match *op {
                "checks" => "check",
                "diff" => "view changes in",
                _ => *op,
            };
            return Some(attempt.name(&format!("{verb} pull request #{id}")));
        }
        ("gh", ["run", op, id, ..])
            if id.parse::<u64>().is_ok() && matches!(*op, "view" | "watch") =>
        {
            return Some(attempt.name(&format!("{op} workflow run {id}")));
        }
        ("gh", ["api", ..]) if github::label(args).is_none() => "call the GitHub API",
        ("du", _) => "measure disk usage",
        ("stat", _) => "inspect file metadata",
        ("osascript", _) => "run a macOS script",
        ("command", ["-v", ..]) => "locate an executable",
        ("swift-format", _) => "format Swift code",
        ("shellcheck", _) => "check shell scripts",
        ("man", _) => "open a manual page",
        ("gem", _) => "manage Ruby gems",
        ("unzip", _) => "extract an archive",
        ("exiftool", _) => "inspect file metadata",
        ("magick", _) => "process an image",
        ("ping" | "ping6", _) => "check connectivity",
        ("hdiutil", _) => "manage a disk image",
        ("iostat", _) => "inspect disk activity",
        ("just", _) => "run a Just recipe",
        ("vhs-kitty", _) => "record a terminal session",
        ("xcrun", _) => "run an Xcode tool",
        ("bazel", _) => "run Bazel",
        ("podman", _) => "run Podman",
        ("uvx", _) => "run a Python tool",
        ("perl", _) => "run a Perl script",
        ("open-computer-use", _) => "control a desktop application",
        ("make", [target, ..])
            if !target.starts_with('-') && !target.contains('=') && identifier(target) =>
        {
            return Some(attempt.text("run make ").name(target));
        }
        ("rg" | "grep", _) => "search files",
        ("ls", _) => "list files",
        ("sed", _) => "process text",
        ("rmdir", _) => "remove a directory",
        ("lsof", _) => "list open files",
        ("printenv", _) => "read an environment variable",
        ("diff" | "cmp", _) => "compare files",
        ("scp", _) => "copy files over SSH",
        ("ssh", _) => "run a remote command",
        ("curl", _) => "send a request",
        ("git", ["checkout", ..]) => "check out a revision or restore files",
        ("git", ["branch", "-d" | "-D" | "--delete", ..]) => "delete a branch",
        ("git", ["branch", ..]) => "run git branch",
        ("git", ["cherry-pick", ..]) => "cherry-pick commits",
        ("git", ["rm", ..]) => "remove tracked files",
        ("git", ["mv", ..]) => "move tracked files",
        ("git", ["merge-file", ..]) => "merge file changes",
        ("git", ["update-ref", ..]) => "update Git references",
        ("git", ["merge", ..]) => "merge changes",
        ("git", ["pull", ..]) => "pull changes",
        ("git", ["switch", ..]) if args.len() != 2 => "switch branches",
        ("git", ["worktree", "move", ..]) => "move a worktree",
        ("git", ["worktree", "prune", ..]) => "prune worktree records",
        ("gh", ["attestation", "verify", ..]) => "verify a GitHub attestation",
        ("gh", ["secret", "set", ..]) => "set a GitHub secret",
        ("gh", ["release", "create", ..]) => "create a release",
        ("gh", ["release", "download", ..]) => "download release assets",
        ("gh", ["stack", "submit", ..]) => "submit a pull request stack",
        ("gh", ["stack", "merge", ..]) => "merge a pull request stack",
        ("gh", ["stack", "view", ..]) => "view a pull request stack",
        ("rex", ["do", ..]) => "run a Rex script",
        ("rex", ["ls", ..]) => "list terminal sessions",
        ("rex", ["actions", ..]) => "list Rex actions",
        ("rex", ["open", ..]) => "open a resource in Rex",
        ("go", ["doc", ..]) => "read Go documentation",
        ("cargo", ["update", ..]) => "update Rust dependencies",
        ("tofu" | "terraform", flags) if flags.iter().any(|arg| arg.starts_with("-chdir=")) => {
            let op = flags.iter().find(|arg| {
                matches!(
                    **arg,
                    "fmt" | "validate" | "init" | "plan" | "apply" | "output" | "state" | "show"
                )
            })?;
            return Some(attempt.text("run ").name(&format!("{program} {op}")));
        }
        ("nc", _) => "run a network command",
        ("diskutil", _) => "manage disks",
        ("scutil", _) => "inspect system configuration",
        ("security", _) => "run a keychain command",
        ("ssh-add", _) => "manage SSH identities",
        ("fs_usage", _) => "inspect filesystem activity",
        ("bbolt", _) => "run a database command",
        ("skopeo", _) => "run a container image command",
        ("sudo", _) => "run a privileged command",
        ("test", _) => "test a condition",
        ("codesign" | "rcodesign", _) => "run a code signing command",
        ("taskpolicy", _) => "run a command with a scheduling policy",
        ("mise" | "rbenv", _) => "run a development environment command",
        ("git", ["merge-tree", ..]) => "preview a merge",
        ("git", ["rebase", ..]) => "rebase commits",
        ("git", ["grep", ..]) => "search repository files",
        ("git", ["config", ..]) => "access Git configuration",
        ("git", ["worktree", "remove", ..]) => "remove a worktree",
        ("gh", ["pr", "checks", ..]) => "check a pull request",
        ("gh", ["pr", "merge", ..]) => "merge a pull request",
        ("gh", ["run", "watch", ..]) => "watch a workflow run",
        ("gh", ["event", "listen", ..]) => "wait for a GitHub event",
        ("gh", ["search", ..]) => "search GitHub",
        ("rex", ["wait", ..]) => "wait for a terminal command",
        ("rex", ["block", "inspect", ..]) => "inspect a terminal pane",
        ("rex", ["api", ..]) => "call the Rex API",
        ("rex", ["run", ..]) => "run a command in Rex",
        ("node" | "python3" | "ruby" | "bash" | "zsh" | "sh", _) => {
            return Some(attempt.text("run a script with ").name(program));
        }
        ("vhs", _) => "record a terminal session",
        ("sqlite3", _) => "run SQLite",
        ("screencapture", _) => "capture the screen",
        ("make", _) => "run Make",
        ("actionlint" | "gitleaks" | "swiftlint" | "tflint" | "staticcheck-extra", _) => {
            return Some(attempt.text("check files with ").name(program));
        }
        ("env", _) => {
            let mut rest = args;
            while let Some((arg, tail)) = rest.split_first() {
                rest = match *arg {
                    "-u" | "--unset" => tail.get(1..)?,
                    "-i" | "--ignore-environment" | "--" => tail,
                    v if v.contains('=') => tail,
                    _ => break,
                };
            }
            return rest
                .first()
                .filter(|s| **s != "env" && !s.starts_with('-'))
                .and_then(|_| super::intent(rest));
        }
        ("git", ["-C", _, rest @ ..]) if rest.first().is_some_and(|op| !op.starts_with('-')) => {
            let mut command = vec!["git"];
            command.extend_from_slice(rest);
            return super::intent(&command);
        }
        (
            "docker" | "kubectl" | "prlctl" | "tmux" | "swift" | "uv" | "launchctl" | "helm"
            | "terrakube" | "codex" | "bao" | "limactl" | "gh",
            [op, ..],
        ) if matches!(
            *op,
            "run"
                | "exec"
                | "compose"
                | "info"
                | "status"
                | "top"
                | "stop"
                | "start"
                | "buildx"
                | "desktop"
                | "get"
                | "logs"
                | "apply"
                | "describe"
                | "job"
                | "list"
                | "show"
                | "restart"
                | "test"
                | "build"
                | "stack"
                | "send-keys"
                | "capture-pane"
                | "list-sessions"
                | "list-windows"
                | "list-panes"
                | "new-window"
                | "set"
                | "resume"
                | "snapshot-list"
                | "capture"
                | "windows"
                | "format"
                | "install"
                | "read"
                | "write"
                | "print"
                | "sync"
                | "bootstrap"
                | "bootout"
        ) =>
        {
            return Some(attempt.text("run ").name(&format!("{program} {op}")));
        }
        _ => return None,
    };
    Some(attempt.text(action))
}

fn diagnostic(program: &str, exit: i32, output: &str) -> Option<&'static str> {
    if exit == 127 && output.contains("command not found") {
        return Some("command not found");
    }
    if program == "ssh" && exit == 255 {
        if output.contains("Could not resolve hostname") {
            return Some("unknown host");
        }
        if output.contains("Permission denied") {
            return Some("permission denied");
        }
        if output.contains("Connection refused") {
            return Some("connection refused");
        }
        if output.contains("timed out") {
            return Some("connection timed out");
        }
        return Some("SSH error");
    }
    if program == "curl" {
        return match exit {
            6 => Some("unknown host"),
            7 => Some("connection failed"),
            22 => Some("HTTP error"),
            28 => Some("request timed out"),
            _ => None,
        };
    }
    for line in output.lines().take(12) {
        if matches!(program, "cargo" | "env" | "make" | "rustc" | "rex")
            && (line.starts_with("error[E") || line.starts_with("error: could not compile"))
        {
            return Some("compilation failed");
        }
        if line.starts_with("test result: FAILED") || line.starts_with("--- FAIL:") {
            return Some("tests failed");
        }
        if program == "git" && line.starts_with("CONFLICT (") {
            return Some("merge conflict");
        }
        if program == "rex" && line.starts_with("Error: block target") {
            return Some("Rex block unavailable");
        }
        if line.starts_with("unknown flag:") || line.starts_with("error: unexpected argument") {
            return Some("invalid option");
        }
        if line.starts_with("fatal: not a git repository") {
            return Some("outside a Git repository");
        }
        if line.starts_with("fatal:") && line.contains("already exists") {
            return Some("target already exists");
        }
        if program == "gh" && (line.starts_with("gh:") || line.starts_with("HTTP ")) {
            for (code, reason) in [
                ("HTTP 404", "resource not found"),
                ("HTTP 403", "access denied"),
                ("HTTP 422", "invalid request"),
                ("HTTP 401", "authentication required"),
            ] {
                if line.contains(code) {
                    return Some(reason);
                }
            }
        }
        if matches!(
            program,
            "ls" | "rg"
                | "cat"
                | "head"
                | "tail"
                | "grep"
                | "cp"
                | "mv"
                | "rmdir"
                | "rm"
                | "mkdir"
                | "sed"
                | "git"
                | "jq"
                | "env"
                | "ssh"
        ) {
            if line.contains("No such file or directory") {
                return Some("path not found");
            }
            if line.contains("Directory not empty") {
                return Some("directory not empty");
            }
            if line.contains("Permission denied") {
                return Some("permission denied");
            }
        }
    }
    None
}
