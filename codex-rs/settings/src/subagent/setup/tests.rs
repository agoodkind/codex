use super::*;

#[test]
fn ag_team_setup_skips_supplied_preferences_and_returns_to_the_last_question() {
    let mut interview = Interview::default();
    interview.answers.work = Some("Go services".into());
    interview.answers.providers = Some("Gemini".into());
    assert!(matches!(
        interview.next_question(),
        Some(Question::Priority)
    ));
    interview.answer(Question::Priority, "Quality".into());
    assert!(matches!(
        interview.next_question(),
        Some(Question::Coordination)
    ));
    interview.answer(Question::Coordination, "Verify and Review Only".into());
    assert!(interview.next_question().is_none());
    assert!(matches!(interview.previous(), Some(Question::Coordination)));
    assert_eq!(interview.answers.providers.as_deref(), Some("Gemini"));
    assert_eq!(interview.answers.priority.as_deref(), Some("Quality"));
    assert!(interview.answers.coordination.is_none());
}
