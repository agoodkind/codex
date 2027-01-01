use super::Generation;
use super::Output;

#[test]
fn ag_suggestion_generation_rejects_unsupported_providers_before_sampling() {
    assert_eq!(
        Generation::select(Some("turn"), false, true, true),
        Generation::UnsupportedProvider
    );
    assert_eq!(
        Generation::select(Some("turn"), true, false, true),
        Generation::Temporary
    );
    assert_eq!(
        Generation::select(Some("turn"), false, true, false),
        Generation::Sample("turn".to_owned())
    );
}

#[test]
fn ag_suggestions_and_titles_ignore_replies_to_a_previous_turn() {
    for output in [Output::Suggestion, Output::Title] {
        assert_eq!(
            output.sample_text("current", "previous", Some("stale".into())),
            None
        );
    }
    assert_eq!(
        Output::Suggestion.sample_text("current", "current", Some("  next  ".into())),
        Some("next".to_owned())
    );
    assert_eq!(
        Output::Suggestion.temporary_text(r#"{"suggestion":"next","extra":true}"#.to_owned()),
        None
    );
}

#[test]
fn ag_provider_override_uses_the_chat_model_only_without_a_task_model() {
    let select = |output: Output, provider| {
        output.target((provider, None), (Some("work"), Some("title")), "chat")
    };
    assert_eq!(select(Output::Suggestion, None), (None, None));
    assert_eq!(
        select(Output::Suggestion, Some("personal")),
        (Some("personal".into()), Some("chat".into()))
    );
    assert_eq!(
        select(Output::Title, Some("personal")),
        (Some("work".into()), Some("title".into()))
    );
}
