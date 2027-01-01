//! [ag] Exercise /model with per-account preferences and delayed discovery.

use super::*;
use codex_config::config_toml::ModelPickerPreference;
use codex_protocol::openai_models::ReasoningEffort::High;
use codex_protocol::openai_models::ReasoningEffort::Medium;
use codex_protocol::openai_models::ReasoningEffortPreset;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_model_commands_open_the_picker_with_one_enter() {
    for command in ["/model", "/models"] {
        let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
        chat.thread_id = Some(ThreadId::new());
        chat.bottom_pane.set_disable_paste_burst(/*disabled*/ true);
        for ch in command.chars() {
            chat.handle_key_event(KeyCode::Char(ch).into());
        }
        chat.handle_key_event(KeyCode::Enter.into());
        let popup = render_bottom_popup(&chat, 120);
        assert!(popup.contains("Select Model"), "{command}: {popup}");
        chat.handle_key_event(KeyCode::Esc.into());
        assert!(chat.no_modal_or_popup_active());
    }
}

#[tokio::test]
async fn ag_fork_model_search_matches_name_id_and_automatic() {
    for (query, expected) in [
        ("neon", "Gemini · Neon"),
        ("gemini-4", "Gemini · Neon"),
        ("auto", "Automatic"),
    ] {
        let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
        let mut model = get_available_model(&chat, "gpt-5.5");
        model.display_name = "Neon".into();
        model.model = "gemini-4".into();
        let request = chat.start_settings_picker(codex_settings::picker::Destination::Preferences);
        chat.on_picker_providers(request, vec![picker_provider("gemini", "Gemini")]);
        chat.on_picker_models(request, "gemini".into(), Ok(vec![model]));
        for ch in query.chars() {
            chat.handle_key_event(KeyCode::Char(ch).into());
        }
        let menu = render_bottom_popup(&chat, 100);
        assert!(menu.contains(&format!("› {expected}")), "{menu}");
    }
}

#[tokio::test]
async fn ag_feature_picker_search_saves_the_account_without_changing_chat() {
    use codex_settings::Event;
    use codex_settings::Page;
    use codex_settings::picker::Destination;
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let preset = get_available_model(&chat, "gpt-5.5");
    let original = chat.config.model_provider_id.clone();
    for page in [Page::TitleModel, Page::SuggestionModel] {
        let request = chat.start_settings_picker(Destination::Feature(page));
        chat.on_picker_providers(
            request,
            vec![
                picker_provider("openai", "OpenAI"),
                picker_provider("work", "Work"),
            ],
        );
        for id in ["openai", "work"] {
            chat.on_picker_models(request, id.into(), Ok(vec![preset.clone()]));
        }
        for ch in "work".chars() {
            chat.handle_key_event(KeyCode::Char(ch).into());
        }
        chat.handle_key_event(KeyCode::Enter.into());
        let selected = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                AppEvent::ForkSetting(Event::SetFeatureModel(destination, Some(target))) => {
                    Some((destination, target))
                }
                _ => None,
            })
            .expect("search selects an account and a model");
        assert_eq!(selected.0, page);
        assert_eq!(selected.1.provider, "work");
        assert_eq!(selected.1.model, preset.model);
        assert_eq!(chat.config.model_provider_id, original);
        let request = chat.start_settings_picker(Destination::Feature(page));
        chat.handle_key_event(KeyCode::Esc.into());
        chat.on_picker_providers(request, vec![picker_provider("work", "Work")]);
        assert!(chat.no_modal_or_popup_active());
    }
}

#[tokio::test]
async fn ag_delegation_picker_updates_only_the_selected_role() {
    use codex_config::config_toml::delegation::Target;
    use codex_protocol::protocol::MultiAgentVersion;
    use codex_settings::Event;
    use codex_settings::picker::Destination;
    use codex_settings::subagent::Action;
    use codex_settings::subagent::Draft;
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let mut model = get_available_model(&chat, "gpt-5.5");
    model.multi_agent_version = None;
    let mut excluded = model.clone();
    excluded.model = "ineligible".into();
    excluded.display_name = "Ineligible".into();
    excluded.multi_agent_version = Some(MultiAgentVersion::Disabled);
    let coordinator = Target {
        provider: "openai".into(),
        model: model.model.clone(),
    };
    let draft = Draft {
        coordinator: coordinator.clone(),
        index: None,
        enter: None,
        subagent: None,
    };
    let request = chat.start_settings_picker(Destination::Delegation(Box::new(draft), false));
    chat.on_picker_providers(request, vec![picker_provider("work", "Work")]);
    chat.on_picker_models(request, "work".into(), Ok(vec![excluded, model.clone()]));
    let menu = render_bottom_popup(&chat, 120);
    assert!(!menu.contains("Ineligible"), "{menu}");
    chat.handle_key_event(KeyCode::Enter.into());
    let draft = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| {
            if let AppEvent::ForkSetting(Event::Delegation(action)) = event
                && let Action::Edit(draft) = *action
            {
                return Some(draft);
            }
            None
        })
        .expect("choosing a subagent reopens the pair editor");
    assert_eq!(draft.coordinator, coordinator);
    assert_eq!(
        draft.subagent,
        Some(Target {
            provider: "work".into(),
            model: model.model
        })
    );
}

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
    assert_eq!(
        confirm_highlight("gemini", "Neon", Medium, false).await,
        ("Neon".into(), Some(Medium))
    );
    assert_eq!(
        confirm_highlight("gemini", "Neon", ReasoningEffortConfig::Low, false).await,
        ("Neon".into(), Some(High))
    );
}

#[tokio::test]
async fn ag_picker_preserves_chat_choices_and_ignores_other_accounts_and_missing_models() {
    let ordinary = confirm_highlight("work", "Neon", Medium, false).await;
    assert_eq!(ordinary.0, "gpt-5.5");
    assert_eq!(
        confirm_highlight("gemini", "removed", Medium, false).await,
        ordinary
    );
    assert_eq!(
        confirm_highlight("gemini", "Neon", Medium, true).await,
        ordinary
    );
}

async fn confirm_highlight(
    account: &str,
    preferred: &str,
    effort: ReasoningEffortConfig,
    previous: bool,
) -> (String, Option<ReasoningEffortConfig>) {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let preset = get_available_model(&chat, "gpt-5.5");
    if previous {
        chat.config.model_provider_id = "gemini".into();
        chat.model_catalog = Arc::new(ModelCatalog::new(
            vec![preset.clone()],
            Some("gemini".into()),
        ));
        chat.set_reasoning_effort(Some(ReasoningEffortConfig::Low));
        chat.open_model_popup();
        chat.dismiss_stale_model_picker();
        chat.config.model_provider_id = "openai".into();
    }
    chat.model_catalog = Arc::new(ModelCatalog::new(
        vec![preset.clone()],
        Some("openai".into()),
    ));
    chat.local_settings.provider_reasoning.model_picker.insert(
        account.into(),
        ModelPickerPreference {
            model: preferred.into(),
            reasoning_effort: Some(effort),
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
    chat.open_provider_reasoning_popup(model, Some(provider));
    assert_eq!(chat.model_catalog.provider(), Some("openai"));
    chat.handle_key_event(KeyCode::Enter.into());
    std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::SelectProviderModel {
                provider,
                model,
                effort,
            } if provider == "gemini" => Some((model, effort)),
            _ => None,
        })
        .expect("Enter confirms the highlighted model and effort")
}

#[tokio::test]
async fn ag_model_picker_separates_the_default_from_the_current_level() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.config.model_provider_id = "gemini".into();
    chat.local_settings.provider_reasoning.model_picker.insert(
        "gemini".into(),
        ModelPickerPreference {
            model: preset.model.clone(),
            reasoning_effort: Some(Medium),
        },
    );
    chat.set_reasoning_effort(Some(High));
    chat.open_provider_reasoning_popup(preset.clone(), Some("gemini".into()));
    let popup = render_bottom_popup(&chat, 120);
    assert!(
        popup.contains("Medium (default)") && popup.contains("High (current)"),
        "{popup}"
    );
    assert!(
        !popup.contains("(preset)") && !popup.contains("Let the provider choose"),
        "{popup}"
    );
    chat.handle_key_event(KeyCode::Esc.into());
    assert_eq!(chat.effective_reasoning_effort(), Some(High));
    chat.open_provider_reasoning_popup(preset.clone(), Some("gemini".into()));
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::SelectProviderModel {
                effort: Some(Medium),
                ..
            }
        ))
    );
    chat.set_reasoning_effort(Some(Medium));
    chat.open_provider_reasoning_popup(preset, Some("gemini".into()));
    let popup = render_bottom_popup(&chat, 120);
    assert!(popup.contains("Medium (default) (current)"), "{popup}");
}

#[tokio::test]
async fn ag_plan_mode_uses_provider_effort_and_restores_normal_default() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.set_feature_enabled(Feature::CollaborationModes, true);
    chat.config.model_provider_id = "gemini".into();
    chat.set_reasoning_effort(Some(High));
    chat.set_plan_mode_reasoning_effort(Some(ReasoningEffortConfig::Low));
    chat.local_settings.provider_reasoning.model_picker.insert(
        "gemini".into(),
        ModelPickerPreference {
            model: "gpt-5.5".into(),
            reasoning_effort: Some(Medium),
        },
    );
    chat.local_settings
        .provider_reasoning
        .plan
        .insert("gemini".into(), High);
    let plan = collaboration_modes::plan_mask(&chat.model_catalog).unwrap();
    let normal = collaboration_modes::default_mode_mask(&chat.model_catalog).unwrap();
    chat.set_collaboration_mask(plan.clone());
    assert_eq!(chat.effective_reasoning_effort(), Some(High));
    chat.set_collaboration_mask(normal);
    assert_eq!(chat.effective_reasoning_effort(), Some(Medium));
    chat.config.model_provider_id = "other".into();
    chat.set_collaboration_mask(plan);
    assert_eq!(
        chat.effective_reasoning_effort(),
        Some(ReasoningEffortConfig::Low)
    );
}
