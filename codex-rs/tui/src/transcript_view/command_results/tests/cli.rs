use super::PR;
use super::completed;
use super::render_labels;
use crate::exec_cell::ExecCall;
use pretty_assertions::assert_eq;

fn labels(call: &ExecCall) -> Vec<String> {
    render_labels(call, |url| {
        assert!(url.starts_with("https://github.com/") || url.starts_with("https://gitlab.com/"))
    })
}

#[test]
fn ag_stack_matches_each_confirmation_once() {
    let output = format!(
        "PR #1 for existing is up to date\n✓ Created PR #42 ({PR}) for auth\n✓ Created PR #42 ({PR}) for auth\n✓ Created PR #43 for api\n✓ Updated base branch for PR #44 to api\n✓ Marked PR #44 as ready for review\n⚠ Disabled auto-merge for PR #45 (incompatible with stacked PRs)\n✓ Stack created on GitHub with 4 PRs (#46)"
    );
    assert_eq!(
        labels(&completed("gh stack submit --auto --open", &output)),
        vec![
            "created PR #42 in acme/widgets from branch auth",
            "created PR #43 from branch api",
            "changed the base branch of PR #44 to api",
            "marked PR #44 ready for review",
            "disabled auto-merge for PR #45"
        ]
    );
    let output = format!("✓ Created PR \x1b]8;;{PR}\x1b\\#42\x1b]8;;\x1b\\ for auth (base: main)");
    assert_eq!(
        labels(&completed("gh stack link auth", &output)),
        vec!["created PR #42 in acme/widgets from branch auth into branch main"]
    );
    let mut call = completed(
        "gh stack submit --auto",
        "✓ Created PR #42 for auth\nfailed to create PR for api",
    );
    call.output.as_mut().expect("completed command").exit_code = Some(4);
    assert_eq!(
        labels(&call),
        vec![
            "created PR #42 from branch auth",
            "stack submission failed (exit 4)"
        ]
    );
}

#[test]
fn ag_stack_distinguishes_queue_and_merge() {
    for (output, expected) in [
        (
            "✓ Merged #42, #43 into main (abcd123)",
            "merged PRs #42 and #43 into main",
        ),
        (
            "✓ Added #42, #43 to the merge queue for main",
            "added PRs #42 and #43 to the merge queue for main",
        ),
        ("✓ Merged #42 into main", "merged PR #42 into main"),
    ] {
        assert_eq!(
            labels(&completed("gh stack merge 99 --yes", output)),
            vec![expected]
        );
    }
}

#[test]
fn ag_review_tools_use_confirmed_targets() {
    for (script, output, expected) in [
        (
            "gt submit --stack",
            "auth: https://app.graphite.dev/github/pr/acme/widgets/42 (created)",
            "created PR #42 in acme/widgets from branch auth",
        ),
        (
            "glab mr create -s auth -b main",
            "https://gitlab.com/acme/platform/widgets/-/merge_requests/42",
            "created MR acme/platform/widgets!42 from branch auth into branch main",
        ),
        (
            "gh api repos/acme/widgets/pulls -f title=private",
            r#"{"number":42,"html_url":"https://github.com/acme/widgets/pull/42","head":{"ref":"auth"}}"#,
            "created PR #42 in acme/widgets from branch auth",
        ),
        (
            "gh api -X PATCH repos/acme/widgets/pulls/42 -f body=private",
            r#"{"number":42,"html_url":"https://github.com/acme/widgets/pull/42"}"#,
            "updated the description of PR acme/widgets#42",
        ),
        (
            "gh api -X PUT repos/acme/widgets/pulls/42/merge",
            r#"{"merged":true}"#,
            "merged PR acme/widgets#42",
        ),
        (
            "gh issue create -t private",
            "https://github.com/acme/widgets/issues/42",
            "created issue acme/widgets#42",
        ),
        (
            "gh release create v1",
            "https://github.com/acme/widgets/releases/tag/v1",
            "published release acme/widgets v1",
        ),
        (
            "gh run view 12 --json workflowName,headBranch,conclusion",
            r#"{"workflowName":"Build","headBranch":"main","conclusion":"success"}"#,
            "workflow Build completed successfully on branch main",
        ),
        (
            "gh run watch 12",
            "* main Build · 12\nX main Build · 12",
            "workflow Build failed on branch main",
        ),
        (
            "git checkout -b topic",
            "Switched to a new branch 'topic'",
            "created and switched to branch topic",
        ),
        (
            "git switch topic",
            "Switched to branch 'topic'",
            "switched to branch topic",
        ),
        ("git branch topic", "", "created branch topic"),
        (
            "git -C src worktree add -b auth 'a b' main",
            "Preparing worktree (new branch 'auth')",
            "created worktree a b for branch auth",
        ),
    ] {
        assert_eq!(
            labels(&completed(script, output)),
            vec![expected],
            "{script}"
        );
    }
    assert_eq!(
        labels(&completed(
            "gh pr checks 42 -R acme/widgets",
            "Fork tests\tpass\t12m\thttps://github.com/acme/widgets/actions/runs/12/job/1\t\nLint\tpass\t22s\thttps://github.com/acme/widgets/actions/runs/12/job/2\t"
        )),
        vec!["checked PR acme/widgets#42 (2 passed)"]
    );
    assert_eq!(
        labels(&completed(
            "gh run view 12",
            "✓ feature/login Checks acme/widgets#42 · 12\nView this run on GitHub: https://github.com/acme/widgets/actions/runs/12"
        )),
        vec!["workflow Checks completed successfully on branch feature/login"]
    );
    let mut call = completed(
        "gh pr checks 42 -R acme/widgets --json bucket",
        r#"[{"bucket":"pass"},{"bucket":"pending"}]"#,
    );
    call.output.as_mut().expect("completed command").exit_code = Some(8);
    assert_eq!(
        labels(&call),
        vec!["checked PR acme/widgets#42 (1 passed, 1 pending)"]
    );
}

#[test]
fn ag_runner_summaries_count_executed_units() {
    for (script, output, expected) in [
        (
            "cargo test -p widgets",
            "test result: ok. 2 passed; 0 failed; 3 ignored; 0 measured; 8 filtered out\ntest result: ok. 1 passed; 0 failed; 0 ignored",
            "ran 3 tests in widgets (3 passed, 3 skipped)",
        ),
        (
            "go test ./...",
            "ok  \texample/api\t0.02s\nok  \texample/web\t(cached)\n?   \texample/doc\t[no test files]",
            "tested 1 package (1 passed, 1 cached)",
        ),
        (
            "pnpm test",
            " Tests  3 passed | 1 skipped (4)",
            "ran 3 tests (3 passed, 1 skipped)",
        ),
        (
            "npm test",
            "Tests: 2 skipped, 5 passed, 7 total",
            "ran 5 tests (5 passed, 2 skipped)",
        ),
        (
            "yarn test",
            "# tests 3\n# pass 2\n# fail 0\n# skipped 1",
            "ran 2 tests (2 passed, 1 skipped)",
        ),
        (
            "bun test",
            " 4 pass\n 1 skip\n 0 fail",
            "ran 4 tests (4 passed, 1 skipped)",
        ),
        (
            "swift test",
            "Executed 3 tests, with 0 failures (0 unexpected) in 0.01 seconds\nExecuted 3 tests, with 0 failures (0 unexpected) in 0.01 seconds",
            "ran 3 tests (3 passed)",
        ),
        (
            "pytest -q",
            "3 passed, 4 skipped in 0.15s",
            "ran 3 tests (3 passed, 4 skipped)",
        ),
        ("make check", "", "completed make check"),
        ("make -n check", "", "previewed make check"),
        ("just lint", "", "completed Just recipe lint"),
        (
            "cargo check -p widgets",
            "    Finished dev profile",
            "checked Cargo project widgets",
        ),
        ("go build ./cmd/app", "", "built Go package ./cmd/app"),
        ("npm run build", "", "completed npm script build"),
        ("swift build", "Build complete!", "built Swift package"),
    ] {
        assert_eq!(
            labels(&completed(script, output)),
            vec![expected],
            "{script}"
        );
    }
    let mut call = completed(
        "cargo test",
        "test result: FAILED. 17 passed; 1 failed; 0 ignored",
    );
    call.output.as_mut().expect("completed command").exit_code = Some(101);
    assert_eq!(
        labels(&call),
        vec![
            "ran 18 tests (17 passed, 1 failed)",
            "command failed (exit 101)"
        ]
    );
}

#[test]
fn ag_infrastructure_distinguishes_plans_and_changes() {
    for (script, output, expected) in [
        (
            "docker build -t acme/widgets:dev .",
            "Successfully tagged acme/widgets:dev",
            "built Docker image acme/widgets:dev",
        ),
        ("docker stop web", "web", "stopped Docker container web"),
        (
            "kubectl apply -n prod -f api.yaml",
            "deployment.apps/api configured",
            "updated deployment api in namespace prod",
        ),
        (
            "tofu plan",
            "Plan: 3 to add, 2 to change, 1 to destroy.",
            "planned 3 additions, 2 changes, and 1 deletion",
        ),
        (
            "terraform apply",
            "Plan: 3 to add, 2 to change, 1 to destroy.\nApply complete! Resources: 3 added, 2 changed, 1 destroyed.",
            "added 3 resources, changed 2, and deleted 1",
        ),
        (
            "tofu destroy",
            "Destroy complete! Resources: 2 destroyed.",
            "deleted 2 resources",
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
fn ag_pull_request_api_read_links_the_selected_review() {
    let call = completed("gh api repos/acme/widgets/pulls/42", PR);
    assert_eq!(super::labels(&call), vec!["viewed PR #42 in acme/widgets"]);
}

#[test]
fn ag_unconfirmed_commands_keep_generic_headings() {
    for (script, output) in [
        (
            "gh stack submit --auto",
            "✓ Stack created on GitHub with 2 PRs (#42)",
        ),
        (
            "gh stack submit --auto",
            "✓ Created PR #41 (https://github.com/acme/widgets/pull/42) for auth",
        ),
        (
            "gh stack merge 42 --yes",
            "Merging #42 into main via squash...",
        ),
        ("gh stack view --json", "Created PR #42 for api"),
        (
            "gh issue view 42",
            "https://github.com/acme/widgets/issues/42",
        ),
        ("gh stack submit --dry-run", "Created PR #42 for auth"),
        ("git worktree list", "worktree /tmp/test"),
        (
            "kubectl apply --dry-run=client -f a",
            "deployment.apps/api configured",
        ),
        ("tofu apply", "Plan: 3 to add, 2 to change, 1 to destroy."),
        ("cargo test --no-run", "test result: ok. 2 passed; 0 failed"),
        ("make --version", ""),
        ("docker build .", "error: naming failed"),
        ("echo 'npm test'", "Tests: 2 passed"),
    ] {
        let outcomes = super::Turn::default().detect(&completed(script, output));
        let inspection = match script {
            "gh stack view --json" => Some("viewed pull request stack"),
            "gh issue view 42" => Some("viewed issue"),
            "git worktree list" => Some("listed worktrees"),
            "cargo test --no-run" | "docker build ." => Some("ran"),
            _ => None,
        };
        if let Some(verb) = inspection {
            assert_eq!(outcomes.len(), 1, "{script}");
            assert_eq!(outcomes[0].verb, verb);
            assert_eq!(outcomes[0].kind, super::super::Kind::Inspection);
        } else {
            assert!(outcomes.is_empty(), "{script}");
        }
    }
}

#[test]
fn ag_dry_runs_and_cached_packages_do_not_claim_changes() {
    let mut plan = completed(
        "terraform plan -detailed-exitcode",
        "Plan: 1 to add, 0 to change, 0 to destroy.",
    );
    plan.output.as_mut().expect("plan output").exit_code = Some(2);
    assert_eq!(
        labels(&plan),
        vec!["planned 1 addition, 0 changes, and 0 deletions"]
    );
    assert_eq!(
        labels(&completed("go test ./...", "ok  \twidgets\t(cached)")),
        vec!["used cached test results for 1 package"]
    );
    assert!(labels(&completed("docker image rm web", "web")).is_empty());
    assert_eq!(
        labels(&completed(
            "kubectl delete deployment api",
            "deployment.apps \"api\" deleted"
        )),
        vec!["deleted deployment api"]
    );
}
