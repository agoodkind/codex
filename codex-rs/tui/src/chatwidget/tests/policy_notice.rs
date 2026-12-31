use super::*;
use codex_protocol::openai_models::DaybreakAvailability;
use codex_protocol::openai_models::ModelAccessPrograms;
use codex_protocol::turn_input::CyberAccessProgram;

#[tokio::test]
async fn ag_policy_notice_uses_catalog_and_respects_feedback_settings() {
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(Some("gpt-6.3-astra")).await;
    let mut model = crate::test_support::TEST_MODEL_PRESETS[0].clone();
    model.model = "gpt-6.3-astra".into();
    model.available_access_programs = Some(ModelAccessPrograms {
        daybreak_availability: DaybreakAvailability::UnavailableForModel,
        has_unknown_cyber_programs: false,
        cyber: vec![CyberAccessProgram::Standard],
    });
    set_test_model_catalog(&mut chat, vec![model]);
    chat.set_model("gpt-6.3-astra");
    for (enabled, replay) in [(true, false), (false, false), (true, true)] {
        chat.config.feedback_enabled = enabled;
        chat.thread_usage.replaying_turn_completion = replay;
        chat.on_cyber_policy_error();
        let cells = drain_insert_history(&mut events);
        let rendered = lines_to_single_string(cells.last().unwrap());
        assert!(rendered.contains("does not support Daybreak"), "{rendered}");
        assert!(!rendered.contains("Apply for Daybreak"));
        assert_eq!(rendered.contains("/feedback"), enabled && !replay);
        assert!(ops.try_recv().is_err());
    }
}
