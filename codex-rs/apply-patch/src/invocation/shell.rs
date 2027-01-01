//! [ag] Recognize patch invocations before checking the filesystem.

use crate::ApplyPatchArgs;
use crate::parser::ParseError;
use crate::parser::parse_patch;
use codex_shell_command::bash::parse_literal_shell_word;
use codex_utils_path_uri::PathConvention;
use codex_utils_path_uri::PathUri;
use std::sync::LazyLock;
use tree_sitter::LanguageError;
use tree_sitter::Parser;
use tree_sitter::Query;
use tree_sitter::QueryCursor;
use tree_sitter::StreamingIterator;
use tree_sitter_bash::LANGUAGE as BASH;

const APPLY_PATCH_COMMANDS: [&str; 2] = ["apply_patch", "applypatch"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ApplyPatchShell {
    Unix,
    PowerShell,
    Cmd,
}

#[derive(Debug, PartialEq)]
pub enum MaybeApplyPatch {
    Body {
        args: ApplyPatchArgs,
        workdir: Option<String>,
    },
    ImplicitInvocation,
    ShellParseError(ExtractHeredocError),
    PatchParseError(ParseError),
    NotApplyPatch,
}

#[derive(Debug, PartialEq)]
pub enum ExtractHeredocError {
    CommandDidNotStartWithApplyPatch,
    UnsupportedInvocation,
    FailedToLoadBashGrammar(LanguageError),
    FailedToParsePatchIntoAst,
    FailedToFindHeredocBody,
}

fn classify_shell_name(shell: &str, convention: PathConvention) -> Option<String> {
    let basename = convention.path_segments(shell).next_back()?;
    let stem = basename
        .rsplit_once('.')
        .and_then(|(stem, _extension)| (!stem.is_empty()).then_some(stem))
        .unwrap_or(basename);
    Some(stem.to_ascii_lowercase())
}

fn classify_shell(shell: &str, flag: &str, convention: PathConvention) -> Option<ApplyPatchShell> {
    classify_shell_name(shell, convention).and_then(|name| match name.as_str() {
        "bash" | "zsh" | "sh" if matches!(flag, "-lc" | "-c") => Some(ApplyPatchShell::Unix),
        "pwsh" | "powershell" if flag.eq_ignore_ascii_case("-command") => {
            Some(ApplyPatchShell::PowerShell)
        }
        "cmd" if flag.eq_ignore_ascii_case("/c") => Some(ApplyPatchShell::Cmd),
        _ => None,
    })
}

fn can_skip_flag(shell: &str, flag: &str, convention: PathConvention) -> bool {
    classify_shell_name(shell, convention).is_some_and(|name| {
        matches!(name.as_str(), "pwsh" | "powershell") && flag.eq_ignore_ascii_case("-noprofile")
    })
}

fn parse_shell_script<'a>(argv: &'a [String], cwd: &PathUri) -> Option<(ApplyPatchShell, &'a str)> {
    let convention = cwd.infer_path_convention()?;
    match argv {
        [shell, flag, script] => classify_shell(shell, flag, convention).map(|shell_type| {
            let script = script.as_str();
            (shell_type, script)
        }),
        [shell, skip_flag, flag, script] => {
            if !can_skip_flag(shell, skip_flag, convention) {
                return None;
            }
            classify_shell(shell, flag, convention).map(|shell_type| {
                let script = script.as_str();
                (shell_type, script)
            })
        }
        _ => None,
    }
}

/// `cwd` supplies the path convention used to interpret the shell executable in `argv`.
pub fn maybe_parse_apply_patch(argv: &[String], cwd: &PathUri) -> MaybeApplyPatch {
    let (body, workdir) = match argv {
        [body] if parse_patch(body).is_ok() => return MaybeApplyPatch::ImplicitInvocation,
        [cmd, body] if APPLY_PATCH_COMMANDS.contains(&cmd.as_str()) => (body.as_str(), None),
        _ => {
            let Some((shell, script)) = parse_shell_script(argv, cwd) else {
                return MaybeApplyPatch::NotApplyPatch;
            };
            if parse_patch(script).is_ok() {
                return MaybeApplyPatch::ImplicitInvocation;
            }
            match extract_apply_patch_from_shell(shell, script) {
                Ok(patch) => patch,
                Err(ExtractHeredocError::CommandDidNotStartWithApplyPatch) => {
                    return MaybeApplyPatch::NotApplyPatch;
                }
                Err(ExtractHeredocError::UnsupportedInvocation) => {
                    return MaybeApplyPatch::PatchParseError(ParseError::InvalidPatchError(
                        "Unsupported apply_patch invocation.".to_owned(),
                    ));
                }
                Err(e) => return MaybeApplyPatch::ShellParseError(e),
            }
        }
    };
    match parse_patch(body) {
        Ok(args) => MaybeApplyPatch::Body { args, workdir },
        Err(e) => MaybeApplyPatch::PatchParseError(e),
    }
}

/// Recognize a standalone apply_patch heredoc, optionally preceded by a single
/// `cd <path> &&`. The outer anchors exclude unrelated commands. Reject unsafe
/// arguments after matching so they cannot fall through and skip patch hooks.
fn extract_apply_patch_from_shell(
    shell: ApplyPatchShell,
    src: &str,
) -> Result<(&str, Option<String>), ExtractHeredocError> {
    static APPLY_PATCH_QUERY: LazyLock<Query> = LazyLock::new(|| {
        let language = BASH.into();
        #[expect(clippy::expect_used)]
        Query::new(
            &language,
            r#"
            (program
              . (redirected_statement
                  body: [
                    (command name: (command_name (word)) @apply_name .) @apply
                    (list
                      . (command name: (command_name (word)) @cd_name .
                                 argument: (_) @cd_path .)
                      "&&"
                      . (command name: (command_name (word)) @apply_name) @apply .)
                  ]
                  redirect: (heredoc_redirect
                              . (heredoc_start)
                              . (heredoc_body) @heredoc
                              . (heredoc_end) .)
                  (#eq? @cd_name "cd")
                  (#any-of? @apply_name "apply_patch" "applypatch")) @statement
              .)
            "#,
        )
        .expect("valid bash query")
    });

    let lang = BASH.into();
    let mut parser = Parser::new();
    parser
        .set_language(&lang)
        .map_err(ExtractHeredocError::FailedToLoadBashGrammar)?;
    let tree = parser
        .parse(src, None)
        .ok_or(ExtractHeredocError::FailedToParsePatchIntoAst)?;

    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&APPLY_PATCH_QUERY, tree.root_node(), src.as_bytes());
    let Some(m) = matches.next() else {
        return Err(ExtractHeredocError::CommandDidNotStartWithApplyPatch);
    };

    if tree.root_node().has_error() {
        return Err(ExtractHeredocError::UnsupportedInvocation);
    }

    let mut heredoc = None;
    let mut cd_path = None;
    for capture in m.captures {
        let node = capture.node;
        let text = &src[node.byte_range()];
        match APPLY_PATCH_QUERY.capture_names()[capture.index as usize] {
            "heredoc" => heredoc = Some(text.trim_end_matches('\n')),
            "statement" if node.named_child_count() != 2 => {
                return Err(ExtractHeredocError::UnsupportedInvocation);
            }
            "cd_name" if node.prev_named_sibling().is_some() => {
                return Err(ExtractHeredocError::UnsupportedInvocation);
            }
            // Keep assignments like LANG=C, but a redirect can fail before the patch runs.
            "apply"
                if node.child_by_field_name("redirect").is_some()
                    || node.child_by_field_name("argument").is_some() =>
            {
                return Err(ExtractHeredocError::UnsupportedInvocation);
            }
            "cd_path" => {
                let dir = match node.kind() {
                    // Windows paths keep their backslashes, including the UNC prefix.
                    "word" if shell != ApplyPatchShell::Unix => text
                        .chars()
                        .all(|c| c.is_alphanumeric() || r"/\._-:@+".contains(c))
                        .then(|| text.to_owned()),
                    "string" if shell != ApplyPatchShell::Unix => text
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .filter(|s| !s.contains(['"', '$', '`', '%', '!', '*', '?', '[', ']']))
                        .map(str::to_owned),
                    // A concatenation can omit punctuation, e.g. the '$' in src$.
                    "word" | "string" | "raw_string" => parse_literal_shell_word(node, src),
                    _ => None,
                }
                // PathUri::join strips tabs and line breaks, which can select a different directory.
                .filter(|dir| {
                    !dir.is_empty() && !dir.starts_with('-') && !dir.contains(['\t', '\n', '\r'])
                })
                .ok_or(ExtractHeredocError::UnsupportedInvocation)?;
                cd_path = Some(dir);
            }
            _ => {}
        }
    }
    Ok((
        heredoc.ok_or(ExtractHeredocError::FailedToFindHeredocBody)?,
        cd_path,
    ))
}
