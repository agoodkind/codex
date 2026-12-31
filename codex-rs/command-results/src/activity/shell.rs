//! [ag] Extract display hints without changing the shell policy parser.
use super::bash;

#[derive(Default)]
pub(super) struct Invocation {
    pub words: Vec<String>,
    pub redirects: Vec<(&'static str, Option<String>)>,
    pub filtered: bool,
    pattern: Option<String>,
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
