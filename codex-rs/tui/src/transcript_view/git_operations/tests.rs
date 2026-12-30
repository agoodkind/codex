use super::Outcome;
use super::detect;
use crate::exec_cell::CommandOutput;
use crate::exec_cell::ExecCall;
use codex_app_server_protocol::CommandExecutionSource;
use pretty_assertions::assert_eq;
use std::time::Duration;

const PR: &str = "https://github.com/acme/widgets/pull/42";

fn completed(script: &str, output: &str) -> ExecCall {
    ExecCall {
        call_id: String::new(),
        command: vec!["/bin/zsh".into(), "-lc".into(), script.into()],
        parsed: Vec::new(),
        output: Some(CommandOutput::new(/*exit_code*/ 0, output.to_owned())),
        source: CommandExecutionSource::UnifiedExecStartup,
        start_time: None,
        duration: Some(Duration::ZERO),
        interaction_input: None,
    }
}

fn outcome(category: u8, verb: &'static str, target: &str) -> Outcome {
    Outcome {
        category,
        verb,
        target: target.to_owned(),
        url: None,
    }
}

fn linked(verb: &'static str) -> Outcome {
    Outcome {
        url: Some(PR.to_owned()),
        ..outcome(3, verb, "widgets#42")
    }
}

#[test]
fn ag_commit_headers_identify_the_new_commits() {
    for (script, output, verb) in [
        (
            "git -C 'my repo' -c color.ui=false --no-pager commit -m test",
            "[main (root-commit) ab12cd3] test",
            "committed",
        ),
        (
            "git --git-dir=.git --work-tree . commit --amend --no-edit",
            "[detached HEAD ab12cd345] test",
            "amended commit",
        ),
        (
            "git cherry-pick 1234567",
            "[topic ab12cd3] test",
            "cherry-picked",
        ),
    ] {
        assert_eq!(
            detect(&completed(script, output)),
            vec![outcome(0, verb, "ab12cd")],
            "{script}"
        );
    }
}

#[test]
fn ag_push_uses_each_updated_remote_branch() {
    let mut call = completed(
        "",
        "To remote\n   abc1234..def5678  local -> main\n * [new branch] HEAD -> feature/a\n + abc1234...def5678 local -> topic (forced update)",
    );
    call.command = vec!["/usr/bin/git".into(), "push".into()];
    assert_eq!(
        detect(&call),
        vec![
            outcome(1, "pushed to", "main"),
            outcome(1, "pushed to", "feature/a"),
            outcome(1, "pushed to", "topic"),
        ]
    );
}

#[test]
fn ag_branch_actions_require_git_confirmation() {
    for (script, output, verb, target) in [
        (
            "git merge --ff-only topic",
            "Updating abc..def\nFast-forward\n file | 1 +",
            "merged",
            "topic",
        ),
        (
            "git merge -m 'merge changes' topic",
            "Merge made by the 'ort' strategy.",
            "merged",
            "topic",
        ),
        (
            "git rebase origin/main",
            "Successfully rebased and updated refs/heads/topic.",
            "rebased onto",
            "origin/main",
        ),
        (
            "git rebase --onto main old topic",
            "Successfully rebased and updated refs/heads/topic.",
            "rebased onto",
            "main",
        ),
    ] {
        assert_eq!(
            detect(&completed(script, output)),
            vec![outcome(2, verb, target)],
            "{script}"
        );
    }
}

#[test]
fn ag_pull_request_urls_identify_the_repository_and_number() {
    for (script, verb) in [
        ("gh pr create -H topic --title 'new feature'", "created"),
        ("gh -R acme/widgets pr edit 42 --title updated", "edited"),
        ("gh pr merge 42 --squash", "merged"),
        ("gh pr comment 42 -b done", "commented on"),
        ("gh pr close 42", "closed"),
        ("gh pr ready 42", "marked ready"),
    ] {
        let output = format!("Result: {PR}#issuecomment-123\n");
        assert_eq!(
            detect(&completed(script, &output)),
            vec![linked(verb)],
            "{script}"
        );
    }
}

#[test]
fn ag_number_fallback_requires_output_and_keeps_head_separate_from_repository() {
    let output = format!("Creating PR #17\n\x1b[32m{PR}\x1b[0m");
    assert_eq!(
        detect(&completed("gh pr create", &output)),
        vec![linked("created")]
    );
    for (script, output, expected) in [
        (
            "gh pr merge",
            "Merged pull request acme/widgets#42",
            linked("merged"),
        ),
        (
            "gh --repo=acme/widgets pr ready",
            "Marked pull request #42 as ready",
            linked("marked ready"),
        ),
        (
            "gh pr close -R acme/widgets",
            "Closed PR #42",
            linked("closed"),
        ),
        (
            "gh pr create -H fork/topic",
            "Created pull request #42",
            outcome(3, "created", "PR #42"),
        ),
        (
            "gh pr edit 17",
            "Edited pull request 42",
            outcome(3, "edited", "PR #42"),
        ),
    ] {
        assert_eq!(
            detect(&completed(script, output)),
            vec![expected],
            "{script}"
        );
    }
}

#[test]
fn ag_chained_commands_consume_each_result_once() {
    let call = completed(
        "git commit -m first && git commit --amend -m second && git push && git push",
        "[main 1234567] first\n[main abcdef0] second\n  1234567..abcdef0 main -> main\nEverything up-to-date",
    );
    assert_eq!(
        detect(&call),
        vec![
            outcome(0, "committed", "123456"),
            outcome(0, "amended commit", "abcdef"),
            outcome(1, "pushed to", "main"),
        ]
    );
    let call = completed("gh pr edit 42 && gh pr edit 42", &format!("{PR}\n{PR}"));
    assert_eq!(detect(&call), vec![linked("edited")]);
}

#[test]
fn ag_only_completed_successful_calls_report_outcomes() {
    let mut call = completed("gh pr create", PR);
    call.duration = None;
    assert!(detect(&call).is_empty());
    call.duration = Some(Duration::ZERO);
    for status in [Some(1), None] {
        call.output.as_mut().expect("fixture output").exit_code = status;
        assert!(detect(&call).is_empty());
    }
    call.output = None;
    assert!(detect(&call).is_empty());
}

#[test]
fn ag_unrelated_commands_and_unconfirmed_actions_do_not_report_outcomes() {
    for (script, output) in [
        ("echo 'gh pr create'", PR),
        ("gh pr view 42", PR),
        ("gh pr list", PR),
        ("gh pr ready 42 --undo", PR),
        ("gh pr merge 42 --auto", PR),
        ("gh pr create --dry-run", PR),
        ("gh pr close 42", ""),
        ("gh pr edit https://github.com/acme/widgets/pull/42", ""),
        (
            "gh pr comment 42 -b test",
            "https://github.com/acme/widgets/issues/42",
        ),
        ("gh pr create || true", PR),
        ("git log", "[main 1234567] title"),
        ("git commit", "[main invalid] title"),
        ("git push", "Everything up-to-date"),
        (
            "git push",
            "remote: Create a pull request at https://github.com/acme/widgets/pull/42",
        ),
        ("git push --dry-run", " * [new branch] HEAD -> main"),
        ("git push", " - [deleted] main -> main"),
        ("git merge topic", "Already up to date."),
        ("git rebase main", "Current branch topic is up to date."),
        ("git switch -c topic", "Switched to a new branch 'topic'"),
        ("git checkout -b topic", "Switched to a new branch 'topic'"),
        ("git branch topic", ""),
    ] {
        assert!(detect(&completed(script, output)).is_empty(), "{script}");
    }
}
