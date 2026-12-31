use super::Part;
use super::Turn;
use crate::exec_cell::CommandOutput;
use crate::exec_cell::ExecCall;
use codex_app_server_protocol::CommandExecutionSource;
use pretty_assertions::assert_eq;
use std::time::Duration;

mod cli;
mod replay;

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

fn labels(call: &ExecCall) -> Vec<String> {
    render_labels(call, |url| assert_eq!(url, PR))
}

fn render_labels(call: &ExecCall, check_link: impl Fn(&str)) -> Vec<String> {
    Turn::default()
        .detect(call)
        .into_iter()
        .map(|outcome| {
            let mut label = format!("{} ", outcome.verb);
            for part in outcome.parts {
                match part {
                    Part::Text(text) => label.push_str(text),
                    Part::Name(name) | Part::Directory(name, _) => label.push_str(&name),
                    Part::Link(name, url) => {
                        check_link(&url);
                        label.push_str(&name);
                    }
                }
            }
            label
        })
        .collect()
}

#[test]
fn ag_saved_shell_results_distinguish_an_empty_search_from_a_missing_input() {
    for (command, code, output, label) in [
        ("rg -F needle *.md", 1, "", "found no matches in *.md"),
        (
            "rg -F needle missing-*.txt",
            2,
            "rg: missing-*.txt: No such file or directory (os error 2)",
            "tried to search files (path not found, exit 2)",
        ),
        (
            "LC_ALL=C make -C project test > tests.log 2>&1",
            2,
            "",
            "tried to run tests with Make, output and errors redirected to tests.log (exit 2)",
        ),
        (
            "env QUIET=1 go test ./...",
            1,
            "--- FAIL: TestExample (0.00s)",
            "tried to run go test (tests failed, exit 1)",
        ),
    ] {
        let mut call = completed(command, output);
        call.output.as_mut().unwrap().exit_code = Some(code);
        assert_eq!(labels(&call), vec![label]);
        assert_eq!(call.output.as_ref().unwrap().aggregated_output(), output);
    }
}

#[test]
fn ag_commit_headers_identify_the_new_commits() {
    for (script, output, expected) in [
        (
            "git -C 'my repo' -c color.ui=false --no-pager commit -m test",
            "[main (root-commit) ab12cd3] test",
            "committed ab12cd to main",
        ),
        (
            "git --git-dir=.git --work-tree . commit --amend --no-edit",
            "[detached HEAD ab12cd345] test",
            "amended commit ab12cd on detached HEAD",
        ),
        (
            "git cherry-pick 1234567",
            "[topic ab12cd3] test",
            "cherry-picked 123456 onto topic",
        ),
    ] {
        assert_eq!(
            labels(&completed(script, output)),
            vec![expected],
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
    call.command = vec!["/usr/bin/git".into(), "push".into(), "origin".into()];
    assert_eq!(
        labels(&call),
        vec![
            "pushed local to origin/main",
            "pushed HEAD to origin/feature/a",
            "pushed local to origin/topic",
        ]
    );
}

#[test]
fn ag_branch_actions_require_git_confirmation() {
    for (script, output, expected) in [
        (
            "git merge --ff-only topic",
            "Updating abc..def\nFast-forward\n file | 1 +",
            "merged topic into release/candidate",
        ),
        (
            "git merge -m 'merge changes' topic",
            "Merge made by the 'ort' strategy.",
            "merged topic into release/candidate",
        ),
        (
            "git rebase origin/main",
            "Rebasing (1/1)\rSuccessfully rebased and updated refs/heads/topic.",
            "rebased topic onto origin/main",
        ),
        (
            "git rebase --onto main old topic",
            "Successfully rebased and updated refs/heads/topic.",
            "rebased topic from old onto main",
        ),
    ] {
        let mut call = completed(script, output);
        call.output.as_mut().expect("completed call").git_branch = Some("release/candidate".into());
        assert_eq!(labels(&call), vec![expected], "{script}");
    }
}

#[test]
fn ag_pull_request_urls_identify_the_repository_and_number() {
    for (script, expected) in [
        (
            "gh pr create -H topic --title 'new feature'",
            "created PR #42 in acme/widgets from branch topic",
        ),
        (
            "gh -R acme/widgets pr edit 42 --title updated",
            "updated the title of PR acme/widgets#42",
        ),
        ("gh pr merge 42 --squash", "merged PR acme/widgets#42"),
        (
            "gh pr comment 42 -b done",
            "added a comment to PR acme/widgets#42",
        ),
        ("gh pr close 42", "closed PR acme/widgets#42"),
        (
            "gh pr ready 42",
            "marked PR acme/widgets#42 ready for review",
        ),
    ] {
        let output = format!("Result: {PR}#issuecomment-123\n");
        assert_eq!(
            labels(&completed(script, &output)),
            vec![expected],
            "{script}"
        );
    }
}

#[test]
fn ag_number_fallback_requires_output_and_keeps_head_separate_from_repository() {
    let output = format!("Creating PR #17\n\x1b[32m{PR}\x1b[0m");
    assert_eq!(
        labels(&completed("gh pr create", &output)),
        vec!["created PR #42 in acme/widgets"]
    );
    for (script, output, expected) in [
        (
            "gh pr merge",
            "Merged pull request acme/widgets#42",
            "merged PR acme/widgets#42",
        ),
        (
            "gh --repo=acme/widgets pr ready",
            "Marked pull request #42 as ready",
            "marked PR acme/widgets#42 ready for review",
        ),
        (
            "gh pr close -R acme/widgets",
            "Closed PR #42",
            "closed PR acme/widgets#42",
        ),
        (
            "gh pr create -H fork/topic",
            "Created pull request #42",
            "created PR #42 from branch fork/topic",
        ),
        (
            "gh pr edit 17 --body-file desc",
            "Edited pull request 42",
            "updated the description of PR #42",
        ),
    ] {
        assert_eq!(
            labels(&completed(script, output)),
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
        labels(&call),
        vec![
            "committed 123456 to main",
            "amended commit abcdef on main",
            "pushed main to main",
        ]
    );
    let call = completed(
        "gh pr edit 42 -b text && gh pr edit 42 -b text",
        &format!("{PR}\n{PR}"),
    );
    assert_eq!(
        labels(&call),
        vec!["updated the description of PR acme/widgets#42"]
    );
}

#[test]
fn ag_completed_failures_report_attempts_without_claiming_success() {
    let mut call = completed("gh pr create", PR);
    call.duration = None;
    assert!(labels(&call).is_empty());
    call.duration = Some(Duration::ZERO);
    call.output.as_mut().expect("fixture output").exit_code = Some(1);
    assert_eq!(
        labels(&call),
        vec!["tried to create a pull request (exit 1)"]
    );
    call.output.as_mut().expect("fixture output").exit_code = None;
    assert!(labels(&call).is_empty());
    call.output = None;
    assert!(labels(&call).is_empty());
}

#[test]
fn ag_unrelated_commands_and_unconfirmed_actions_do_not_report_outcomes() {
    for (script, output) in [
        ("echo 'gh pr create'", PR),
        ("gh pr view --web 42", PR),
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
        ("git switch -c topic", ""),
        ("git checkout -b topic", "Already on 'topic'"),
    ] {
        assert!(labels(&completed(script, output)).is_empty(), "{script}");
    }
    for (script, output, expected) in [
        ("gh pr list", PR, "listed pull requests"),
        ("git log", "[main 1234567] title", "viewed commit history"),
        ("git branch --list topic", "topic", "listed branches"),
    ] {
        let result = Turn::default().detect(&completed(script, output));
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].verb, expected);
    }
}

#[test]
fn ag_edit_identifies_all_changed_fields_without_showing_content() {
    for (flags, expected) in [
        (
            "-t new -F - --add-label bug",
            "updated the title and description of PR acme/widgets#42 and added label bug",
        ),
        (
            "--body='private text'",
            "updated the description of PR acme/widgets#42",
        ),
        (
            "-Bmain",
            "changed the base branch of PR acme/widgets#42 to main",
        ),
        (
            "--add-label documentation",
            "added label documentation to PR acme/widgets#42",
        ),
        (
            "--remove-label=bug",
            "removed label bug from PR acme/widgets#42",
        ),
        (
            "--add-reviewer alice",
            "requested a review from @alice on PR acme/widgets#42",
        ),
        (
            "--remove-reviewer org/team",
            "removed @org/team as a reviewer from PR acme/widgets#42",
        ),
        ("--add-assignee @me", "assigned PR acme/widgets#42 to @me"),
        (
            "--remove-assignee alice",
            "unassigned @alice from PR acme/widgets#42",
        ),
        (
            "--add-project 'New roadmap'",
            "added PR acme/widgets#42 to project New roadmap",
        ),
        (
            "--remove-project old",
            "removed PR acme/widgets#42 from project old",
        ),
        ("-m v2", "set the milestone of PR acme/widgets#42 to v2"),
        (
            "--remove-milestone",
            "removed the milestone from PR acme/widgets#42",
        ),
        (
            "--attach 'images/login.png#preview'",
            "attached login.png to PR acme/widgets#42",
        ),
    ] {
        assert_eq!(
            labels(&completed(&format!("gh pr edit 42 {flags}"), PR)),
            vec![expected],
            "{flags}"
        );
    }
    assert!(labels(&completed("gh pr edit 42", PR)).is_empty());
    let mut partial = completed("gh pr edit 42 --attach broken.png", PR);
    partial.output.as_mut().expect("completed call").exit_code = Some(1);
    assert_eq!(
        labels(&partial),
        vec!["tried to edit pull request #42 (exit 1)"]
    );
}

#[test]
fn ag_branch_details_come_from_the_saved_result() {
    assert_eq!(
        labels(&completed(
            "git merge --ff-only origin/main",
            "Fast-forward"
        )),
        vec!["merged origin/main"]
    );
    assert_eq!(
        labels(&completed(
            "gh pr create --head feature/login --base main",
            PR
        )),
        vec!["created PR #42 in acme/widgets from branch feature/login into branch main"]
    );
    let result = format!(
        r#"{{"url":"{PR}","headRefName":"feature/login","baseRefName":"main","state":"MERGED"}}"#
    );
    assert_eq!(
        labels(&completed(
            "gh pr merge 42 && gh pr view 42 --json url,headRefName,baseRefName,state",
            &result
        )),
        vec!["merged feature/login into main (PR acme/widgets#42)"]
    );
}
