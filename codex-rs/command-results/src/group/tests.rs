use super::*;
use crate::brief;
use crate::brief::Action;
use crate::brief::Command;
use crate::brief::State;
use crate::brief::Summary;

#[test]
fn ag_failed_calls_break_the_worktree_and_checkout_association() {
    let worktree = Outcome::new(Kind::Branch, "created worktree").directory("tree");
    let checkout = Outcome::new(Kind::Branch, "switched to branch").name("topic");
    let command = ["git worktree add --detach tree".into()];
    let checkout_command = ["git switch topic".into()];
    for failed in [false, true] {
        let mut results = vec![vec![checkout.clone()], vec![worktree.clone()]];
        let calls = [
            Some(Call {
                command: &command,
                cwd: Some(Path::new("project")),
                slot: Some(1),
                success: true,
                output: "",
                branch: None,
            }),
            Some(Call {
                command: &[],
                cwd: None,
                slot: None,
                success: !failed,
                output: "",
                branch: None,
            }),
            Some(Call {
                command: &checkout_command,
                cwd: Some(Path::new("project/tree")),
                slot: Some(0),
                success: true,
                output: "",
                branch: None,
            }),
        ];
        let original = results.clone();
        let associations =
            reconcile(&mut results, 3, calls.into_iter(), |args| args.join(" ")).checkouts;
        assert_eq!(results, original);
        if failed {
            assert!(associations.is_empty());
        } else {
            assert_eq!(
                associations,
                [Checkout {
                    tree: 1,
                    branch: None,
                    switch: 0,
                    relation: " for branch ",
                    name: "topic".into(),
                }]
            );
        }
    }
}

#[test]
fn ag_collapsed_commands_preserve_confirmed_work_and_count_failures_separately() {
    let confirmed = Outcome::new(Kind::NewReview, "created")
        .part(Part::Link("#1".into(), "https://example.org/1".into()));
    let failure = Outcome::new(Kind::Failure, "failed");
    let results = vec![vec![confirmed.clone(), failure]];
    assert!(standalone(false, &results));
    assert!(standalone(true, &[]));
    assert!(!brief::standalone_review(&results));
    assert!(brief::standalone_review(&[vec![confirmed.clone()]]));
    let mut summary = Summary::default();
    let state = State::shell(true, Some(1), &results[0]);
    let action = summary.record::<()>(state, false, || {
        brief::shell_action(
            Command::Run,
            state,
            &results[0],
            None,
            || panic!("unexpected command text"),
            |_| panic!("unexpected label"),
        )
    });
    assert_eq!(action, Some(Action::Result(vec![confirmed])));
    assert_eq!((summary.executed, summary.failed), (1, 1));
    assert!(has_result(Some(1), true));
    assert!(!has_result(Some(1), false));
}

#[test]
fn ag_pending_rejected_and_interrupted_calls_do_not_count_as_executions() {
    let mut summary = Summary::default();
    for state in [
        State::shell(false, None, &[]),
        State::shell(true, None, &[]),
        State::shell(true, Some(130), &[]),
    ] {
        let result = summary.record::<()>(state, false, || panic!("unexpected completed command"));
        assert_eq!(result.is_some(), state != State::Pending);
    }
    assert_eq!((summary.executed, summary.failed), (0, 0));
    assert_eq!((summary.rejected, summary.interrupted), (1, 1));
    let observation = Outcome::new(Kind::Observation, "checked");
    assert_eq!(State::shell(true, Some(1), &[observation]), State::Done);
}

#[test]
fn ag_directory_specific_inspections_keep_their_own_labels() {
    let left = Outcome::new(Kind::Inspection, "checked working tree status");
    let right = Outcome::new(Kind::Inspection, "checked branch");
    assert!(join_inspections(&left, &right).is_none());
    let compact = Outcome::new(Kind::Inspection, "checked files").shortened(left.clone());
    assert!(join_inspections(&compact, &right).is_none());
    assert_eq!(
        brief::shell_action::<()>(
            Command::Run,
            State::Done,
            &[left],
            Some("project"),
            || panic!("unexpected command text"),
            |_| panic!("unexpected label"),
        ),
        Action::Target("Checked", "project".into(), " status".into())
    );
}
