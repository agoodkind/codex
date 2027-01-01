use super::Completion;
use super::PendingQuestion;
use super::Summaries;
use super::Summary;
use super::resume_after_replacement;

#[test]
fn ag_summary_completion_fills_each_missing_part_once_per_item() {
    let mut summaries = Summaries::new(false, false);
    summaries.observe_delta(0, "partial");
    summaries.observe_heading(0);
    assert_eq!(summaries.finish(0, "full", &[]), None);

    summaries.observe_heading(1);
    summaries.observe_delta(1, "");
    assert_eq!(summaries.finish(1, "second", &[]), Some(Summary::Text));
    assert_eq!(summaries.finish(1, "second", &[]), None);
    assert_eq!(
        summaries.finish(2, "third", &[]),
        Some(Summary::SectionThenText)
    );

    summaries.start_item();
    assert_eq!(summaries.finish(0, "next", &[]), Some(Summary::Text));
}

#[test]
fn ag_summary_completion_skips_initial_text_and_invalid_parts() {
    let mut summaries = Summaries::new(false, false);
    assert_eq!(summaries.finish(-1, "invalid", &[]), None);
    assert_eq!(summaries.finish(0, "first", &["first".into()]), None);
    assert_eq!(summaries.finish(1, "", &[]), None);
    assert_eq!(
        summaries.finish(1, "next", &[]),
        Some(Summary::SectionThenText)
    );
}

#[test]
fn ag_openai_uses_done_events_only_for_sequential_cutoff() {
    let mut deltas = Summaries::new(true, false);
    assert_eq!(deltas.finish(0, "first", &[]), None);
    let mut sequential = Summaries::new(true, true);
    assert_eq!(
        sequential.finish(0, "first", &["first".into()]),
        Some(Summary::Text)
    );
    assert_eq!(
        sequential.finish(1, "second", &[]),
        Some(Summary::SectionThenText)
    );
}

#[test]
fn ag_only_tools_that_can_prompt_the_user_register_a_question() {
    for name in ["request_user_input", "request_permissions", "exec_command"] {
        let mut pending = PendingQuestion::default();
        pending.observe_call(name, "call");
        pending.observe_call("other", "ignored");
        assert_eq!(pending.waiting_call(true, 1, 0).as_deref(), Some("call"));
    }
}

#[test]
fn ag_only_a_single_waiting_question_can_replace_the_drain() {
    let question = || {
        let mut pending = PendingQuestion::default();
        pending.observe_call("request_user_input", "first");
        pending.observe_call("exec_command", "second");
        pending
    };
    assert_eq!(
        question().waiting_call(true, 1, 0).as_deref(),
        Some("second")
    );
    assert_eq!(question().waiting_call(false, 1, 0), None);
    assert_eq!(question().waiting_call(true, 2, 0), None);
    assert_eq!(question().waiting_call(true, 1, 1), None);
}

#[test]
fn ag_interrupted_responses_cannot_pause_or_publish_reactions() {
    for completion in [
        Completion::Interrupted,
        Completion::after_response(true, false),
        Completion::after_response(false, true),
    ] {
        assert!(!completion.can_pause_for_update(true, false, false));
        assert!(!completion.can_publish_reaction(true, false));
    }
    let complete = Completion::after_response(false, false);
    assert!(complete.can_pause_for_update(true, false, false));
    assert!(!complete.can_pause_for_update(false, false, false));
    assert!(!complete.can_pause_for_update(true, true, false));
    assert!(!complete.can_pause_for_update(true, false, true));
    assert!(complete.can_publish_reaction(true, false));
    assert!(!complete.can_publish_reaction(false, false));
    assert!(!complete.can_publish_reaction(true, true));
}

#[test]
fn replacement_resumes_sampling_only_for_a_running_turn() {
    assert!(resume_after_replacement(true, false));
    assert!(!resume_after_replacement(false, false));
    assert!(!resume_after_replacement(true, true));
}
