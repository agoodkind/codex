use crate::session::tests::make_session_and_context_with_auth_and_config_and_rx;
use crate::state::TurnKind;
use codex_config::config_toml::ModelPickerPreference;
use codex_login::CodexAuth;
use codex_models_manager::model_info::model_info_from_slug;
use codex_protocol::config_types::ModeKind;
use codex_protocol::openai_models::ModelsResponse;
use codex_protocol::openai_models::ReasoningEffort;
use codex_protocol::openai_models::ReasoningEffortPreset;
use pretty_assertions::assert_eq;
use std::sync::Arc;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn ag_active_turn_uses_provider_defaults_for_both_modes() -> anyhow::Result<()> {
    let (session, turn, _events) = make_session_and_context_with_auth_and_config_and_rx(
        CodexAuth::from_api_key("Test API Key"),
        Vec::new(),
        |config| {
            let provider = config.model_provider_id.clone();
            let mut model = model_info_from_slug("Neon");
            model.supported_reasoning_levels = [
                ReasoningEffort::Low,
                ReasoningEffort::Medium,
                ReasoningEffort::High,
            ]
            .into_iter()
            .map(|effort| ReasoningEffortPreset {
                effort,
                description: String::new(),
            })
            .collect();
            config.model = Some(model.slug.clone());
            config.model_catalog = Some(ModelsResponse {
                models: vec![model],
            });
            config.model_reasoning_effort = Some(ReasoningEffort::Low);
            config.plan_mode_reasoning_effort = Some(ReasoningEffort::Low);
            config
                .provider_reasoning
                .plan
                .insert(provider.clone(), ReasoningEffort::High);
            config.provider_reasoning.model_picker.insert(
                provider,
                ModelPickerPreference {
                    model: "Neon".into(),
                    reasoning_effort: Some(ReasoningEffort::Medium),
                },
            );
        },
    )
    .await;
    let finish = Arc::new(Notify::new());
    session
        .spawn_held_turn(Arc::clone(&turn), TurnKind::Regular, Arc::clone(&finish))
        .await;
    for (mode, expected) in [
        (ModeKind::Plan, ReasoningEffort::High),
        (ModeKind::Default, ReasoningEffort::Medium),
    ] {
        session
            .switch_collaboration_mode(&turn.sub_id, mode, None)
            .await?;
        let step = session
            .capture_step_context(Arc::clone(&turn), &CancellationToken::new())
            .await?;
        assert_eq!(step.settings.reasoning_effort(), Some(&expected));
        let saved = session.thread_settings_snapshot().await;
        assert_eq!(saved.collaboration_mode.reasoning_effort(), Some(expected));
    }
    finish.notify_one();
    Ok(())
}
