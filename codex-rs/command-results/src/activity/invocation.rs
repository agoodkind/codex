//! [ag] Resolve literal operations inside known wrappers.
use super::super::Kind;
use super::super::Outcome;
use super::shell;

pub(super) struct Command<'a> {
    pub program: &'a str,
    pub args: &'a [&'a str],
    background: bool,
}

pub(super) fn skip_options<'a>(
    mut args: &'a [&'a str],
    values: &[&str],
    switches: &[&str],
) -> Option<&'a [&'a str]> {
    while let Some((arg, tail)) = args.split_first() {
        if *arg == "--" {
            return Some(tail);
        }
        if arg.is_empty() {
            return None;
        }
        if !arg.starts_with('-') {
            break;
        }
        args = if values.contains(arg) {
            tail.get(1..)?
        } else if switches.contains(arg)
            || arg
                .split_once('=')
                .is_some_and(|(k, _)| values.contains(&k))
        {
            tail
        } else {
            return None;
        };
    }
    Some(args)
}

impl<'a> Command<'a> {
    pub fn resolve(argv: &'a [&'a str]) -> Option<Self> {
        let mut words = argv;
        let mut background = false;
        for _ in 0..5 {
            let (program, mut args) = words.split_first()?;
            let program = program.rsplit('/').next()?;
            match program {
                "" => return None,
                "time" if args.first() == Some(&"-l") => {
                    words = &args[1..];
                    continue;
                }
                "taskpolicy" if args.first() == Some(&"-b") => {
                    background = true;
                    words = &args[1..];
                    continue;
                }
                _ if matches!(args, ["--version"] | ["--help"]) => {
                    return Some(Self {
                        program,
                        args,
                        background,
                    });
                }
                "env" => {
                    args = skip_options(
                        args,
                        &["-u", "--unset", "-C", "--chdir"],
                        &["-i", "--ignore-environment"],
                    )?;
                    while let [assignment, tail @ ..] = args {
                        if !assignment.contains('=') {
                            break;
                        }
                        args = tail
                    }
                    words = args;
                    continue;
                }
                "uv" if args.first() == Some(&"run") => {
                    words = skip_options(
                        &args[1..],
                        &[
                            "--project",
                            "--python",
                            "--group",
                            "--with",
                            "--directory",
                            "--extra",
                        ],
                        &[
                            "--locked",
                            "--no-project",
                            "--frozen",
                            "--isolated",
                            "--quiet",
                            "--no-sync",
                        ],
                    )?;
                    continue;
                }
                "tmux" => args = skip_options(args, &["-L", "-S", "-f"], &["-u"])?,
                "rex" => {
                    args = skip_options(
                        args,
                        &["-S", "-C", "--server", "--client", "--timeout"],
                        &["--json"],
                    )?
                }
                "kubectl" => {
                    args = skip_options(
                        args,
                        &[
                            "-n",
                            "--namespace",
                            "--context",
                            "--kubeconfig",
                            "--cluster",
                            "--user",
                        ],
                        &[],
                    )?
                }
                "docker" => {
                    args = skip_options(args, &["-H", "--host", "--context", "--config"], &[])?
                }
                "gh" => args = skip_options(args, &["-R", "--repo"], &[])?,
                "go" if args.first() == Some(&"-C") => args = args.get(2..)?,
                "codex" => {
                    args = skip_options(args, &["-c", "--config", "--profile"], &["--no-daemon"])?
                }
                "cargo" => {
                    if let [toolchain, tail @ ..] = args
                        && toolchain.starts_with('+')
                    {
                        args = tail
                    }
                    args = skip_options(args, &["--config"], &["--quiet", "-q"])?;
                }
                "git" => args = super::git_args(args)?,
                "tofu" => args = skip_options(args, &["-chdir"], &[])?,
                "make" => {
                    args = skip_options(
                        args,
                        &["-C", "--directory", "-f", "--file", "-j"],
                        &["-s", "--silent"],
                    )?
                }
                _ => {}
            }
            return Some(Self {
                program,
                args,
                background,
            });
        }
        None
    }

    fn wrapped(&self) -> Option<(&'static str, Option<&'a str>, &'a [&'a str])> {
        let (scope, target, inner) = match (self.program, self.args) {
            ("ssh", args) => {
                let (host, inner) = skip_options(
                    args,
                    &["-p", "-o", "-i", "-J", "-F", "-l"],
                    &["-T", "-t", "-q", "-n"],
                )?
                .split_first()?;
                (" on remote host", Some(*host), inner)
            }
            ("docker", ["exec", args @ ..]) => {
                let (container, inner) = skip_options(
                    args,
                    &["-u", "--user", "-e", "--env", "-w", "--workdir"],
                    &["-i", "-t", "-it"],
                )?
                .split_first()?;
                (" in Docker container", Some(*container), inner)
            }
            ("prlctl", ["exec", vm, tail @ ..]) => (
                " in Parallels VM",
                Some(*vm),
                skip_options(tail, &[], &["--current-user", "--without-shell"])?,
            ),
            ("limactl", ["shell", args @ ..]) => {
                let (vm, inner) =
                    skip_options(args, &["--workdir", "--shell"], &[])?.split_first()?;
                (" in Lima VM", Some(*vm), inner)
            }
            ("kubectl", ["exec", tail @ ..]) => {
                let at = tail.iter().position(|a| *a == "--")?;
                let target = tail[..at].first().copied().filter(|s| !s.starts_with('-'));
                (" in Kubernetes pod", target, &tail[at + 1..])
            }
            ("rex", ["run", tail @ ..]) => (
                " in Rex",
                None,
                tail.get(tail.iter().position(|a| *a == "--")? + 1..)?,
            ),
            _ => return None,
        };
        let target = target.filter(|s| {
            !s.is_empty()
                && s.len() <= 48
                && !s.starts_with('-')
                && shell::displayable(s)
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._- ".contains(&c))
        });
        Some((scope, target, inner))
    }

    pub fn action(&self, depth: u8) -> Option<Outcome> {
        let attempt = Outcome::new(Kind::Attempt, "tried to");
        if self.args.contains(&"--help")
            && matches!(
                self.program,
                "agent-gate" | "prlctl" | "gha-mac-broker" | "pdfm-mcp"
            )
        {
            return Some(attempt.text("read help for ").name(self.program));
        }
        if matches!(self.args, ["--version"] | ["version"])
            && matches!(
                self.program,
                "terrakube" | "helm" | "cargo" | "clyde" | "rustc" | "codex" | "agent-gate"
            )
        {
            return Some(attempt.text("check the version of ").name(self.program));
        }
        if depth < 4
            && let Some((scope, target, inner)) = self.wrapped()
        {
            let nested = if matches!(self.program, "ssh" | "rex")
                && let [script] = inner
                && script.contains(' ')
            {
                let parsed = shell::parse(script)?;
                if parsed.filtered || !parsed.redirects.is_empty() {
                    return None;
                }
                let args = parsed.words.iter().map(String::as_str).collect::<Vec<_>>();
                Self::from_inner(&args, depth)
            } else {
                Self::from_inner(inner, depth)
            };
            let action = nested.unwrap_or_else(|| attempt.text("run a command"));
            if let Some(name) = target {
                return Some(action.text(scope).text(" ").name(name));
            }
            return Some(action.text(match self.program {
                "ssh" => " on a remote host",
                "prlctl" => " in a Parallels VM",
                "docker" => " in a Docker container",
                "limactl" => " in a Lima VM",
                "kubectl" => " in a Kubernetes pod",
                _ => scope,
            }));
        }
        let verb = match (self.program, self.args) {
            (binary, args) if binary.ends_with(".test") => {
                let pattern = args.windows(2).find(|pair| pair[0] == "-test.bench")?[1];
                let name = pattern.strip_prefix('^')?.strip_suffix('$')?;
                if name.starts_with("Benchmark")
                    && name.len() <= 80
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && shell::displayable(name)
                {
                    let benchmark = attempt.text("run ").name(name);
                    return Some(if self.background {
                        benchmark.text(" in background mode")
                    } else {
                        benchmark
                    });
                }
                "run a Go benchmark"
            }
            ("dpkg", ["-l", ..]) => "look up packages",
            ("sandbox-exec", ["-p" | "-f", _, _, ..]) => "run a command in the macOS sandbox",
            ("swift", [file, ..]) if file.ends_with(".swift") => "run a Swift script",
            ("op", ["item", "list", ..]) => "list 1Password items",
            ("op", ["whoami", ..]) => "check the 1Password account",
            ("opencode", ["mcp", "list", ..]) => "list OpenCode MCP servers",
            ("npm", ["ls", ..]) => "list npm packages",
            ("npm", ["exec", ..]) => "run a package command with npm",
            ("mv", _) => "move files",
            ("open", _) => "open a file or application",
            ("log", ["show", ..]) => "read system logs",
            ("launchctl", ["managername", ..]) => "identify the launchd manager",
            ("terrakube", ["organization-variable", "list", ..]) => {
                "list Terrakube organization variables"
            }
            ("clang", args) if args.contains(&"-E") => "preprocess source files",
            ("rust-lld", _) => "link Rust build artifacts",
            ("docker", ["compose", "--dry-run", ..]) => "preview Docker Compose changes",
            ("clyde", ["listen", ..]) => "start a Clyde listener",
            ("go-mk", ["scaffold", ..]) => "scaffold a Go project",
            ("berylax", ["apply", ..]) => "apply router configuration",
            ("rg" | "grep", _) => "search files",
            ("ls", _) => "list files",
            ("cat", _) => "read files",
            ("cp", _) => "copy files",
            ("du", _) => "measure disk usage",
            ("curl", _) => "send a request",
            ("jq", _) => "filter JSON",
            ("sqlite3", _) => "run SQLite",
            ("ssh", _) => "run a remote command",
            ("powershell.exe" | "pwsh", _) => "run PowerShell",
            ("cmd.exe", _) => "run a Windows command",
            ("sh" | "zsh" | "bash", _) => "run a shell command",
            ("python" | "python3", _) => "run Python",
            ("docker", ["run", ..]) => "start a Docker container",
            ("docker", ["desktop", "status", ..]) => "check Docker Desktop status",
            ("docker", ["desktop", "start", ..]) => "start Docker Desktop",
            ("limactl", ["template", "copy", ..]) => "copy a Lima template",
            ("vmctl", ["tart", "exec", ..]) => "run a command in a Tart VM",
            ("vmctl", ["registry", "serve", ..]) => "start a VM image registry",
            ("vmctl", ["box", "images", ..]) => "list VM images",
            ("kubectl", ["wait", ..]) => "wait for a Kubernetes resource",
            ("kubectl", ["config", "current-context", ..]) => {
                "check the current Kubernetes context"
            }
            ("kubectl", ["delete", ..]) => "delete Kubernetes resources",
            ("docker", ["compose", ..]) => "run Docker Compose",
            ("docker", ["top", ..]) => "list container processes",
            ("docker", ["info", ..]) => "inspect Docker",
            ("docker", ["build" | "buildx", ..]) => "build a container image",
            ("docker", ["start", ..]) => "start a container",
            ("docker", ["stop", ..]) => "stop a container",
            ("prlctl", ["set", ..]) => "change VM settings",
            ("prlctl", ["resume", ..]) => "resume a VM",
            ("prlctl", ["snapshot-list", ..]) => "list VM snapshots",
            ("tmux", ["list-sessions", ..]) => "list tmux sessions",
            ("tmux", ["list-panes", ..]) => "list tmux panes",
            ("tmux", ["list-windows", ..]) => "list tmux windows",
            ("tmux", ["new-window", ..]) => "create a tmux window",
            ("tmux", ["capture-pane", ..]) => "read a tmux pane",
            ("rex", ["run", ..]) => "run a terminal command",
            ("rex", ["do", ..]) => "run a Rex script",
            ("rex", ["send", ..]) => "send terminal input",
            ("rex", ["session", "inspect", ..]) => "inspect a Rex session",
            ("rex", ["session", "rename", ..]) => "rename a Rex session",
            ("rex", ["block", "call", ..]) => "call a Rex pane method",
            ("gh", ["api", ..]) => "call the GitHub API",
            ("gh", ["pr", "reopen", ..]) => "reopen a pull request",
            ("gh", ["repo", "list", ..]) => "list GitHub repositories",
            ("gh", ["release", "verify-asset", ..]) => "verify a release asset",
            ("gh", ["secret", "set", ..]) => "set a GitHub secret",
            ("gh", ["secret", "list", ..]) => "list GitHub secrets",
            ("rex", ["ls", ..]) => "list Rex sessions",
            ("rex", ["actions", ..]) => "list Rex actions",
            ("rex", ["open", ..]) => "open a resource in Rex",
            ("rex", ["block", "inspect", ..]) => "inspect a terminal pane",
            ("gh", ["stack", "init", ..]) => "initialize a pull request stack",
            ("gh", ["stack", "rebase", ..]) => "rebase a pull request stack",
            ("gh", ["stack", "push", ..]) => "push a pull request stack",
            ("gh", ["run", "download", ..]) => "download workflow artifacts",
            ("gh", ["run", "list", ..]) => "list workflow runs",
            ("gh", ["run", "view", ..]) => "view a workflow run",
            ("git", ["merge-tree", ..]) => "preview a merge",
            ("git", ["show", ..]) => "view a Git object",
            ("git", ["diff", ..]) => "view changes",
            ("git", ["rebase", ..]) => "rebase commits",
            ("launchctl", ["print", ..]) => "inspect a macOS service",
            ("helm", ["show", "chart", ..]) => "read Helm chart metadata",
            ("helm", ["template", ..]) => "render a Helm chart",
            ("helm", ["pull", ..]) => "download a Helm chart",
            ("helm", ["version", ..]) => "check the Helm version",
            ("helm", ["show", "values", ..]) => "read Helm chart values",
            ("swift", ["test", ..]) => "run Swift tests",
            ("swift", ["format", ..]) => "format Swift code",
            ("go", ["test", ..]) => "run Go tests",
            ("go", ["run", ..]) => "run a Go program",
            ("go", ["doc", ..]) => "read Go documentation",
            ("cargo", ["test", ..]) => "run Rust tests",
            ("cargo", ["build", ..]) => "build Rust code",
            ("cargo", ["clippy", ..]) => "run Clippy",
            ("cargo", ["fmt", ..]) => "run rustfmt",
            ("cargo", ["check", ..]) => "check Rust code",
            ("make", ["test", ..]) => "run tests with Make",
            ("make", ["check", ..]) => "run checks with Make",
            ("make", ["build", ..]) => "build with Make",
            ("make", _) => "run Make",
            ("uv", ["sync", ..]) => "sync Python dependencies",
            ("mypy" | "basedpyright", _) => "check Python types",
            ("ruff", ["check", ..]) => "lint Python code",
            ("swiftlint" | "gofmt" | "rustfmt" | "actionlint", _) => {
                return Some(attempt.text("check files with ").name(self.program));
            }
            ("tofu", ["init", ..]) => "initialize OpenTofu",
            ("tofu", ["validate", ..]) => "validate OpenTofu configuration",
            ("tofu", ["providers", "lock", ..]) => "lock OpenTofu providers",
            ("tofu", ["providers", ..]) => "list OpenTofu providers",
            ("tofu-workflows", ["queue", ..]) => "queue a workflow",
            ("tofu-workflows", ["workspace", "style", ..]) => "check workspace style",
            ("terrakube", ["job", "wait", ..]) => "wait for a Terrakube job",
            ("terrakube", ["job", "get", ..]) => "inspect a Terrakube job",
            ("terrakube", ["whoami", ..]) => "check Terrakube identity",
            ("agent-gate", ["managed-hook", ..]) => "run an Agent Gate hook",
            ("agent-gate", ["config", "--help"]) => "read Agent Gate configuration help",
            ("clyde" | "lms", ["daemon", "status", ..]) => {
                return Some(attempt.text("check daemon status for ").name(self.program));
            }
            ("lms", ["ps", ..]) => "list loaded models",
            ("lms", ["codebase", "status", ..]) => "check indexing status",
            ("codex", ["app-server", "daemon", "status", ..]) => "check Codex daemon status",
            ("codex", ["app-server", "--listen", ..]) => "start the Codex app server",
            ("magick", ["montage", ..]) => "combine images",
            ("bao", ["kv", "metadata", "get", ..]) => "read secret metadata from OpenBao",
            ("chmod", _) => "change file permissions",
            ("pkg-config", _) => "look up package metadata",
            ("tofu-workflows", ["workspace", "validate", ..]) => "validate a workspace",
            ("terrakube", ["job", "list", ..]) => "list Terrakube jobs",
            ("terrakube", ["login", ..]) => "sign in to Terrakube",
            ("agent-gate", ["validate", ..]) => "validate Agent Gate rules",
            ("agent-gate", ["config", "check", ..]) => "check Agent Gate configuration",
            ("agent-gate", ["query", ..]) => "query Agent Gate",
            ("agent-gate", ["update", ..]) => "update Agent Gate",
            ("codex", ["features", "list", ..]) => "list Codex features",
            ("codex", ["login", "status", ..]) => "check Codex sign-in status",
            ("codex", ["exec", ..]) => "run Codex noninteractively",
            ("codex", ["resume", ..]) => "resume a Codex session",
            ("bao", ["kv", "get", ..]) => "read a secret from OpenBao",
            ("bao", ["kv", "list", ..]) => "list OpenBao keys",
            ("bao", ["token", "lookup", ..]) => "inspect an OpenBao token",
            ("bao", ["status", ..]) => "check OpenBao status",
            _ => return None,
        };
        Some(attempt.text(verb))
    }

    fn from_inner(words: &[&str], depth: u8) -> Option<Outcome> {
        Command::resolve(words)?.action(depth + 1)
    }
}
