//! [ag] Verify that the Fork editor persists account choices independently of chat settings.

use super::*;
use crate::app::test_support::make_test_app;
use codex_settings::subagent::Edit;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_delegation_saves_pairs_and_access() -> color_eyre::Result<()> {
    let mut app = Box::pin(make_test_app()).await;
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let pairs = serde_json::json!([{"coordinator":{"provider":"work","model":"Neon"},"subagent":{"provider":"openai","model":"worker"}}]);
    app.save_delegation(
        &mut server,
        Edit::Pairs(serde_json::from_value(pairs.clone())?),
    )
    .await?;
    let access = codex_protocol::delegation::CoordinationLevel::Review.suggested();
    app.save_delegation(&mut server, Edit::Access(access))
        .await?;
    let (reopened, _) = app.load_local_settings().await?;
    assert_eq!(serde_json::to_value(&reopened.delegation.pairs)?, pairs);
    let key = reopened.delegation.pairs[0].key();
    let choice = reopened.delegation.subagent(key).expect("saved pair");
    assert_eq!(choice.model, "worker");
    assert_eq!(
        choice.mode,
        codex_config::config_toml::SubagentModelMode::Force
    );
    assert_eq!(reopened.delegation.access, access);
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
