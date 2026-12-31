//! [ag] Verify that the Fork editor persists account choices independently of chat settings.

use super::*;
use crate::app::test_support::make_test_app;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_subagent_model_saves_each_rule_and_restores_automatic() -> color_eyre::Result<()> {
    use codex_config::config_toml::SubagentModel;
    use codex_config::config_toml::SubagentModelMode as Mode;

    let mut app = Box::pin(make_test_app()).await;
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let previous_model = app.config.model.clone();
    for mode in [Mode::Prefer, Mode::Default, Mode::Force] {
        let choice = SubagentModel {
            provider: "work".into(),
            model: "Neon".into(),
            mode,
        };
        app.save_subagent_model(&mut server, Some(choice.clone()))
            .await?;
        let (reopened, _) = app.load_local_settings().await?;
        assert_eq!(reopened.subagent_model.as_ref(), Some(&choice));
        assert_eq!(
            app.chat_widget.local_settings.subagent_model.as_ref(),
            Some(&choice)
        );
    }
    app.save_subagent_model(&mut server, None).await?;
    let (reopened, _) = app.load_local_settings().await?;
    assert_eq!(reopened.subagent_model, None);
    assert_eq!(app.config.model, previous_model);
    Ok(())
}

#[tokio::test]
async fn ag_fork_settings_save_and_clear_provider_preference() -> color_eyre::Result<()> {
    let mut app = Box::pin(make_test_app()).await;
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let plan = codex_protocol::openai_models::ReasoningEffort::High;
    let provider = "gemini.work".to_string();
    let preference = ModelPickerPreference {
        model: "Neon".into(),
        reasoning_effort: Some(codex_protocol::openai_models::ReasoningEffort::Medium),
    };
    let previous_model = app.config.model.clone();
    app.handle_fork_setting(
        &mut server,
        Event::SaveModel(
            provider.clone(),
            Some(preference.clone()),
            Some(plan.clone()),
        ),
    )
    .await;
    let (reopened, _) = app.load_local_settings().await?;
    assert_eq!(reopened.provider_reasoning.plan.get(&provider), Some(&plan));
    assert_eq!(
        reopened.provider_reasoning.model_picker.get(&provider),
        Some(&preference)
    );
    assert_eq!(
        app.chat_widget
            .local_settings
            .provider_reasoning
            .model_picker
            .get(&provider),
        Some(&preference)
    );
    assert_eq!(app.config.model, previous_model);
    app.handle_fork_setting(&mut server, Event::SaveModel(provider.clone(), None, None))
        .await;
    let (reopened, _) = app.load_local_settings().await?;
    assert!(!reopened.provider_reasoning.plan.contains_key(&provider));
    assert!(
        !reopened
            .provider_reasoning
            .model_picker
            .contains_key(&provider)
    );
    assert!(
        !app.chat_widget
            .local_settings
            .provider_reasoning
            .model_picker
            .contains_key(&provider)
    );
    Ok(())
}
