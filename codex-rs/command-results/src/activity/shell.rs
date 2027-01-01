//! [ag] Extract display hints without changing the shell policy parser.
use super::Kind;
use super::Outcome;
use super::bash;

#[derive(Default)]
pub(super) struct Invocation {
    pub words: Vec<String>,
    pub redirects: Vec<(&'static str, Option<String>)>,
    pub filtered: bool,
    pattern: Option<String>,
    pub(super) pattern_directory: Option<String>,
}

pub(super) fn displayable(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    ![
        "secret",
        "credential",
        "password",
        "token",
        "private",
        "auth",
        "key",
        ".env",
        "vault",
        "/bao/",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

// Keep unknown arguments in place. Removing one could turn an option value
// into an apparent subcommand.
pub(super) fn parse(script: &str) -> Option<Invocation> {
    let tree = bash::try_parse_shell(script)?;
    let root = tree.root_node();
    if root.has_error() || root.named_child_count() != 1 {
        return None;
    }
    let mut node = root.named_child(0)?;
    let mut pending = vec![node];
    while let Some(part) = pending.pop() {
        if matches!(
            part.kind(),
            "command_substitution"
                | "process_substitution"
                | "expansion"
                | "simple_expansion"
                | "arithmetic_expansion"
        ) {
            return None;
        }
        let mut walk = part.walk();
        pending.extend(part.named_children(&mut walk));
    }
    let mut invocation = Invocation::default();
    if node.kind() == "redirected_statement" {
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            if child.kind() == "command" {
                continue;
            }
            if child.kind() != "file_redirect" {
                return None;
            }
            let raw = script.get(child.byte_range())?.trim();
            if raw == "2>&1" {
                // Both streams still appear in the transcript when stdout uses the terminal.
                if invocation.redirects.is_empty() {
                    continue;
                }
                if let Some(last) = invocation.redirects.last_mut()
                    && last.0 == "output"
                {
                    last.0 = "output and errors";
                } else {
                    return None;
                }
                continue;
            }
            let stream = if raw.starts_with("2>") {
                "errors"
            } else if raw.starts_with('>') || raw.starts_with("1>") {
                "output"
            } else if raw.starts_with('<') {
                "input"
            } else {
                return None;
            };
            let destination = child.child_by_field_name("destination")?;
            let path = bash::parse_literal_shell_word(destination, script)?;
            // Restrict headings to ordinary log names, never arbitrary paths.
            let name = path
                .rsplit('/')
                .next()
                .filter(|s| {
                    displayable(&path)
                        && s.len() <= 64
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                        && [".log", ".txt", ".json", ".out", ".err"]
                            .iter()
                            .any(|ext| s.ends_with(ext))
                })
                .map(str::to_owned);
            invocation.redirects.push((stream, name));
        }
        node = node.child_by_field_name("body")?;
    }
    if node.kind() == "pipeline" {
        if node.named_child_count() != 2 {
            return None;
        }
        let left = node.named_child(0)?;
        let right = node.named_child(1)?;
        if right.kind() != "command"
            || script.get(left.end_byte()..right.start_byte())?.trim() != "|"
        {
            return None;
        }
        let filter = bash::parse_literal_shell_word(
            right.child_by_field_name("name")?.named_child(0)?,
            script,
        )?;
        if !matches!(filter.as_str(), "rg" | "grep") {
            return None;
        }
        invocation.filtered = true;
        node = left;
    }
    if node.kind() != "command" {
        return None;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match child.kind() {
            "variable_assignment" if invocation.words.is_empty() => continue,
            "command_name" if invocation.words.is_empty() => invocation.words.push(
                bash::parse_literal_shell_word(child.named_child(0)?, script)?,
            ),
            "word" | "number" | "string" | "raw_string" | "concatenation"
                if !invocation.words.is_empty() =>
            {
                // Only display a trailing, unquoted extension pattern. Never expand it.
                if child.kind() == "word" && child.end_byte() == node.end_byte() {
                    let pattern = script.get(child.byte_range())?;
                    if let Some((dir, glob)) = pattern.rsplit_once('/')
                        && let Some(extension) = glob.strip_prefix("*.")
                        && !extension.is_empty()
                        && extension.bytes().all(|b| b.is_ascii_alphanumeric())
                        && super::identifier(dir)
                        && displayable(dir)
                    {
                        invocation.pattern_directory = dir.rsplit('/').next().map(str::to_owned);
                    }
                    if let Some(ext) = pattern.strip_prefix("*.")
                        && !ext.is_empty()
                        && ext.len() <= 12
                        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
                        && displayable(pattern)
                    {
                        invocation.pattern = Some(pattern.to_owned());
                    }
                }
                invocation
                    .words
                    .push(bash::parse_literal_shell_word(child, script).unwrap_or_default());
            }
            _ => return None,
        }
    }
    Some(invocation)
}

pub(super) fn invocation(command: &[String]) -> Option<Invocation> {
    if let Some((_, script)) = bash::extract_bash_command(command) {
        return parse(script);
    }
    if let [script] = command {
        return parse(script);
    }
    Some(Invocation {
        words: command.to_vec(),
        ..Default::default()
    })
}

pub(super) fn summarize(command: &[String], exit: i32, output: &str) -> Option<Outcome> {
    if matches!(exit, 0 | 130) {
        return None;
    }
    let parsed = invocation(command)?;
    let words = parsed.words.iter().map(String::as_str).collect::<Vec<_>>();
    let inner = super::invocation::Command::resolve(&words)?;
    if !parsed.filtered
        && parsed.redirects.is_empty()
        && let Some(report) = super::reports::result(&inner, exit, output)
    {
        return Some(report);
    }
    let program = inner.program;
    let args = inner.args;
    let attempt = |verb| Outcome::new(Kind::Attempt, "tried to").text(verb);
    let mut action = if parsed.filtered {
        match (program, args) {
            ("git", ["branch", flags @ ..])
                if flags.is_empty() || matches!(flags, ["-a" | "-r" | "--list"]) =>
            {
                attempt("search Git branches")
            }
            ("git", ["log", ..]) => attempt("search commit history"),
            ("git", ["status", ..]) => attempt("search Git status output"),
            ("gh", ["api", ..]) => attempt("search GitHub API output"),
            ("op", ["item", "list", ..]) => attempt("filter a 1Password item list"),
            ("ps", _) => attempt("search the process list"),
            ("ls", _) => attempt("search a directory listing"),
            _ => return None,
        }
    } else {
        inner.action(0)?
    };
    if !parsed.filtered && parsed.redirects.is_empty() && matches!(program, "rg" | "grep" | "ls") {
        if program != "ls" && exit == 1 && output.trim().is_empty() {
            let mut result = Outcome::new(
                Kind::Observation,
                if args.contains(&"--files") {
                    "found no files"
                } else {
                    "found no matches"
                },
            );
            if let Some(pattern) = &parsed.pattern
                && matches!(args,[query,""]|["-F"|"-n"|"-i",query,""] if !query.is_empty() && !query.starts_with('-'))
            {
                result = result.text("in ").name(pattern);
            }
            return Some(result);
        }
        let prefix = format!("{program}: ");
        let reason = output
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .find_map(|line| {
                if line.contains("No such file or directory") {
                    Some("path not found")
                } else if line.contains("Is a directory") {
                    Some("expected a file, found a directory")
                } else if line.contains("Permission denied") {
                    Some("permission denied")
                } else {
                    None
                }
            });
        if let Some(reason) = reason {
            return Some(
                action
                    .text(" (")
                    .text(reason)
                    .text(", exit ")
                    .name(&exit.to_string())
                    .text(")"),
            );
        }
    }
    for (stream, path) in &parsed.redirects {
        let Some(path) = path
            .as_ref()
            .filter(|_| !matches!(program, "op" | "bao") && !args.contains(&"secret"))
        else {
            action = action.text(", redirected ").text(stream);
            continue;
        };
        action = action
            .text(", ")
            .text(stream)
            .text(if *stream == "input" {
                " from "
            } else {
                " redirected to "
            })
            .name(path);
    }
    Some(action.text(" (exit ").name(&exit.to_string()).text(")"))
}

#[cfg(test)]
mod tests {
    use super::super::super::Part;
    use super::super::attempt;
    #[test]
    fn ag_redirects_and_wrappers_do_not_disclose_secret_paths() {
        for script in [
            "env PRIVATE=value bao kv metadata get private/path > credentials.json 2>&1",
            "LC_ALL=C gh secret set API_KEY < private.txt",
            "ssh user@host 'cat /private/path' 2> token.log",
        ] {
            let op = attempt(&[script.to_owned()], 1, "").expect("safe operation");
            let text = format!("{op:?}");
            for hidden in [
                "PRIVATE",
                "value",
                "API_KEY",
                "credentials",
                "private",
                "user@",
                "token.log",
            ] {
                assert!(!text.contains(hidden));
            }
        }
    }

    #[test]
    fn ag_pipeline_does_not_attribute_the_exit_to_a_stage() {
        let pipeline = attempt(&["git status --short | grep item".into()], 1, "").unwrap();
        assert_eq!(pipeline.verb, "tried to");
        assert!(
            pipeline
                .parts
                .contains(&Part::Text("search Git status output"))
        );
        assert!(attempt(&["MODE=$(tool) make test".into()], 1, "").is_none());
        assert!(attempt(&["foo && bar".into()], 1, "").is_none());
    }

    #[test]
    fn ag_wrapped_attempts_hide_assignments_and_arguments() {
        let action = attempt(
            &["MODE=hidden docker exec -i app env DEBUG=true cargo test".into()],
            1,
            "",
        )
        .expect("nested operation");
        assert_eq!(
            &action.parts[..2],
            &[
                Part::Text("run Rust tests"),
                Part::Text(" in Docker container")
            ]
        );
        assert!(action.parts.contains(&Part::Name("app".to_owned())));
        let redirected = attempt(
            &["MODE=hidden make -C project test > suite.log 2>&1".into()],
            2,
            "",
        )
        .expect("redirected test");
        assert!(redirected.parts.contains(&Part::Text("output and errors")));
        assert!(
            redirected
                .parts
                .contains(&Part::Name("suite.log".to_string()))
        );
        assert!(!format!("{redirected:?}").contains("hidden"));
    }

    #[test]
    fn ag_identifies_a_timed_background_benchmark_with_separate_logs() {
        let op=attempt(&["env MODE=quiet /usr/bin/time -l taskpolicy -b ./bench.test -test.run '^$' -test.bench '^BenchmarkIndex$' > low.out 2> low.err".into()],143,"").unwrap();
        assert!(op.parts.contains(&Part::Name("BenchmarkIndex".into())));
        assert!(op.parts.contains(&Part::Text(" in background mode")));
        assert!(op.parts.contains(&Part::Name("low.out".into())));
        assert!(op.parts.contains(&Part::Name("low.err".into())));
    }

    #[test]
    fn ag_display_handles_patterns_and_ambiguous_pipelines() {
        let label = |script: &str| attempt(&[script.into()], 1, "");
        assert_eq!(label("rg needle *.txt").unwrap().verb, "found no matches");
        assert_eq!(label("ps aux | grep needle").unwrap().verb, "tried to");
        assert!(label("git push | grep done").is_none());
        assert!(label("rg needle $(command)").is_none());
    }
}
