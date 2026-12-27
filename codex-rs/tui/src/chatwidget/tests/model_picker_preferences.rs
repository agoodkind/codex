use super::*;
use codex_config::config_toml::ModelPickerPreference;
use codex_protocol::openai_models::ReasoningEffortPreset;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_pending_provider_shows_loading_until_discovery_fails() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.model_catalog = Arc::new(ModelCatalog::new(vec![preset], Some("openai".into())));
    chat.open_model_popup();
    let request = chat.model_popup_request_id.unwrap();
    chat.on_picker_providers(
        request,
        vec![
            picker_provider("openai", "OpenAI"),
            picker_provider("gemini", "Gemini"),
        ],
    );
    let pending = render_bottom_popup(&chat, 120);
    assert!(pending.contains("Gemini (loading...)"), "{pending}");
    assert!(!pending.contains("(disabled)"), "{pending}");
    chat.on_picker_models(request, "gemini".into(), Err("Missing key".into()));
    let failed = render_bottom_popup(&chat, 120);
    assert!(
        failed.contains("Gemini (disabled)") && failed.contains("Missing key"),
        "{failed}"
    );
}

#[tokio::test]
async fn ag_model_picker_highlights_preferences_without_switching_until_acceptance() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.model_catalog = Arc::new(ModelCatalog::new(
        vec![preset.clone()],
        Some("openai".into()),
    ));
    chat.local_settings.model_picker.insert(
        "gemini".into(),
        ModelPickerPreference {
            model: "Neon".into(),
            reasoning_effort: Some(ReasoningEffortConfig::Medium),
        },
    );
    chat.open_model_popup();
    let request = chat.model_popup_request_id.unwrap();
    chat.on_picker_providers(
        request,
        vec![
            picker_provider("openai", "OpenAI"),
            picker_provider("gemini", "Gemini"),
        ],
    );
    let mut neon = preset.clone();
    neon.model = "Neon".into();
    neon.display_name = "Neon".into();
    neon.default_reasoning_effort = ReasoningEffortConfig::High;
    neon.supported_reasoning_efforts = [ReasoningEffortConfig::High, ReasoningEffortConfig::Medium]
        .into_iter()
        .map(|effort| ReasoningEffortPreset {
            effort,
            description: String::new(),
        })
        .collect();
    chat.on_picker_models(request, "gemini".into(), Ok(vec![preset, neon]));
    chat.handle_key_event(KeyCode::Down.into());
    chat.handle_key_event(KeyCode::Enter.into());
    let (parent, page) = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::OpenProviderPage { parent, page, .. } => Some((parent, page)),
            _ => None,
        })
        .expect("the Gemini row opens the model list");
    chat.open_provider_page(request, parent, page);
    chat.handle_key_event(KeyCode::Enter.into());
    let (provider, model) = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::ProviderReasoning {
                provider, model, ..
            } => Some((provider, model)),
            _ => None,
        })
        .expect("the highlighted model opens the effort list");
    assert_eq!(model.model, "Neon");
    chat.open_provider_reasoning_popup(model, Some(provider));
    assert_eq!(chat.model_catalog.provider(), Some("openai"));
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event,
        AppEvent::SelectProviderModel { provider, model, effort: Some(ReasoningEffortConfig::Medium), .. }
            if provider == "gemini" && model == "Neon"
    )));
}
