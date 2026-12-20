//! Model-family presentation at constrained sizes and with configured list bindings.

use super::app_server::configured_thread_session;
use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_side_chat_picker_only_offers_supported_session_choices() {
    use codex_protocol::openai_models::ModelAccessPrograms;
    use codex_protocol::openai_models::ReasoningEffortPreset;
    use codex_protocol::turn_input::CyberAccessProgram;

    for providers_loaded in [false, true] {
        let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
        chat.thread_id = Some(ThreadId::new());
        chat.set_side_conversation_active(true);
        let mut preset = get_available_model(&chat, "gpt-5.5");
        preset.model = "alternative".into();
        preset.display_name = "Alternative".into();
        preset.default_reasoning_effort = ReasoningEffortConfig::Persistent;
        preset.supported_reasoning_efforts = [
            ReasoningEffortConfig::Persistent,
            ReasoningEffortConfig::Medium,
        ]
        .into_iter()
        .map(|effort| ReasoningEffortPreset {
            effort,
            description: String::new(),
        })
        .collect();
        let mut restricted = preset.clone();
        restricted.model = "restricted".into();
        restricted.display_name = "Restricted".into();
        restricted.available_access_programs = Some(ModelAccessPrograms {
            cyber: vec![CyberAccessProgram::DaybreakRed],
            daybreak_availability: Default::default(),
        });
        chat.model_catalog = Arc::new(ModelCatalog::new(
            vec![restricted, preset],
            Some("openai".into()),
        ));
        chat.dispatch_command(SlashCommand::Model);
        let request = chat
            .model_popup_request_id
            .expect("side chat opened /model");
        if providers_loaded {
            chat.on_picker_providers(request, vec![("openai".into(), "OpenAI".into())]);
        }
        let popup = render_bottom_popup(&chat, 120);
        assert!(popup.contains("Alternative"), "{popup}");
        assert!(!popup.contains("Restricted"), "{popup}");
        chat.handle_key_event(KeyCode::Enter.into());
        loop {
            match events.try_recv().expect("expected session model selection") {
                AppEvent::OpenReasoningPopup { model } => chat.open_reasoning_popup(model),
                AppEvent::ProviderReasoning {
                    provider, model, ..
                } => {
                    chat.open_provider_reasoning_popup(model, Some(provider));
                }
                AppEvent::SelectSessionModel { model, effort, .. }
                | AppEvent::SelectProviderModel { model, effort, .. } => {
                    assert_eq!(model, "alternative");
                    assert_eq!(effort, Some(ReasoningEffortConfig::Medium));
                    break;
                }
                _ => {}
            }
        }
    }
}

#[tokio::test]
async fn ag_provider_picker_remembers_effort_for_each_provider_and_model() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let mut preset = get_available_model(&chat, "gpt-5.5");
    preset.default_reasoning_effort = ReasoningEffortConfig::Low;
    preset.supported_reasoning_efforts = [ReasoningEffortConfig::Low, ReasoningEffortConfig::High]
        .into_iter()
        .map(
            |effort| codex_protocol::openai_models::ReasoningEffortPreset {
                effort,
                description: String::new(),
            },
        )
        .collect();
    chat.model_catalog = Arc::new(ModelCatalog::new(vec![preset.clone()], Some("work".into())));
    chat.config.model_provider_id = "work".into();
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));
    chat.open_model_popup();
    chat.dismiss_stale_model_picker();
    chat.config.model_provider_id = "personal".into();
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::Low));
    chat.open_provider_reasoning_popup(preset, Some("work".into()));
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event,
        AppEvent::SelectProviderModel { provider, effort: Some(ReasoningEffortConfig::High), .. }
            if provider == "work"
    )));
}

#[tokio::test]
async fn ag_provider_picker_distinguishes_omitted_effort_from_none() {
    for (configured, select_none) in [(false, false), (true, false), (true, true)] {
        let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
        chat.thread_id = Some(ThreadId::new());
        let mut preset = get_available_model(&chat, "gpt-5.5");
        preset.default_reasoning_effort = ReasoningEffortConfig::None;
        preset.supported_reasoning_efforts.clear();
        if configured {
            preset.supported_reasoning_efforts.push(
                codex_protocol::openai_models::ReasoningEffortPreset {
                    effort: ReasoningEffortConfig::None,
                    description: String::new(),
                },
            );
        }
        chat.open_provider_reasoning_popup(preset, Some("work".into()));
        if configured {
            let popup = render_bottom_popup(&chat, 100);
            assert!(
                popup.contains("Default") && popup.contains("None"),
                "{popup}"
            );
            if select_none {
                chat.handle_key_event(KeyCode::Down.into());
            }
            chat.handle_key_event(KeyCode::Enter.into());
        }
        let effort = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                AppEvent::SelectProviderModel {
                    provider, effort, ..
                } if provider == "work" => Some(effort),
                _ => None,
            })
            .expect("provider model selection");
        assert_eq!(effort, select_none.then_some(ReasoningEffortConfig::None));
    }
}

#[tokio::test]
async fn ag_provider_picker_keeps_repeated_model_ids_and_search_during_discovery() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    set_chatgpt_auth(&mut chat);
    chat.thread_id = Some(ThreadId::new());
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.model_catalog = Arc::new(ModelCatalog::new(
        vec![preset.clone()],
        Some("openai".into()),
    ));
    chat.open_model_popup();
    let request = chat.model_popup_request_id.unwrap();
    chat.on_picker_providers(
        request,
        vec![
            ("work".into(), "Work".into()),
            ("openai".into(), "OpenAI".into()),
            ("personal".into(), "Personal".into()),
        ],
    );
    chat.on_picker_models(request, "work".into(), Ok(vec![preset.clone()]));
    let labels = render_bottom_popup(&chat, 120);
    assert!(labels.contains("ChatGPT ·"), "{labels}");
    assert!(labels.contains("Work ·"), "{labels}");
    for ch in "work".chars() {
        chat.handle_key_event(KeyCode::Char(ch).into());
    }
    chat.on_picker_models(request, "personal".into(), Err("Missing key".into()));
    let filtered = render_bottom_popup(&chat, 120);
    assert!(filtered.contains("Work ·"), "{filtered}");
    assert!(!filtered.contains("ChatGPT ·"), "{filtered}");
    chat.handle_key_event(KeyCode::Enter.into());
    let (provider, model) = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::ProviderReasoning {
                provider, model, ..
            } => Some((provider, model)),
            _ => None,
        })
        .expect("show the selected provider’s reasoning options");
    assert_eq!(provider, "work");
    chat.open_provider_reasoning_popup(model, Some(provider));
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event,
            AppEvent::SelectProviderModel { provider, model, effort: Some(_) }
                if provider == "work" && model == preset.model
        ))
    );
    assert_eq!(chat.model_catalog.provider(), Some("openai"));
}

#[tokio::test]
async fn model_picker_compact_hint_and_actions_follow_configured_bindings() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let mut keymap = crate::keymap::RuntimeKeymap::defaults();
    keymap.list.accept = vec![key_hint::plain(KeyCode::F(3))];
    keymap.list.cancel = vec![key_hint::plain(KeyCode::F(2))];
    chat.bottom_pane.set_keymap_bindings(&keymap);
    chat.open_all_models_popup();
    let popup = render_bottom_popup(&chat, /*width*/ 40);
    assert_eq!(popup.lines().last().unwrap().trim(), "f3 select · f2 back");
    chat.handle_key_event(KeyEvent::from(KeyCode::F(3)));
    assert_matches!(rx.try_recv(), Ok(AppEvent::OpenReasoningPopup { .. }));
    chat.handle_key_event(KeyEvent::from(KeyCode::F(2)));
    assert!(chat.no_modal_or_popup_active());
}

#[tokio::test]
async fn model_picker_opens_after_discovery_populates_an_empty_catalog() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let presets = chat.model_catalog.models().to_vec();
    Arc::make_mut(&mut chat.model_catalog).set_models(Vec::new());
    chat.open_model_popup();
    let loading = render_bottom_popup(&chat, /*width*/ 80);
    let loading_title = loading.lines().find(|line| line.contains("Loading models"));
    insta::assert_snapshot!(loading_title.unwrap().trim(), @"Loading models…");
    let obsolete = chat.model_popup_request_id.unwrap();
    assert!(chat.welcome_models().is_none());
    chat.handle_key_event(KeyCode::Esc.into());
    assert!(chat.no_modal_or_popup_active());
    chat.open_model_popup();
    assert!(!chat.on_models_loaded(obsolete, Ok(presets.clone())));
    let request_id = chat.model_popup_request_id.unwrap();
    assert!(chat.on_models_loaded(request_id, Ok(presets)));
    assert!(chat.welcome_models().is_some());
    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert_chatwidget_snapshot!("model_selection_popup", popup);
}

#[tokio::test]
async fn daybreak_refresh_releases_queued_input_only_after_the_current_lookup_finishes() {
    let (mut chat, _events, mut ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.status_account_display = Some(StatusAccountDisplay::ApiKey);
    chat.set_feature_enabled(Feature::CliDaybreak, /*enabled*/ true);
    chat.set_feature_enabled(Feature::ApiKeyCyberAccessPrograms, /*enabled*/ true);
    chat.set_daybreak_enabled(/*enabled*/ true);
    chat.refresh_account_scoped_models();
    let stale = chat.model_popup_request_id.unwrap();
    assert!(chat.queue_user_message("queued prompt".into()));
    chat.refresh_account_scoped_models();
    let current = chat.model_popup_request_id.unwrap();

    chat.on_models_loaded(stale, Ok(Vec::new()));
    assert_eq!(chat.queued_user_message_texts(), ["queued prompt"]);
    chat.on_models_loaded(current, Err("discovery timed out".into()));
    assert_matches!(next_submit_op(&mut ops), Op::UserTurn { .. });
    assert!(chat.queued_user_message_texts().is_empty());
}

#[tokio::test]
async fn model_picker_restores_provider_models_and_ignores_late_replies() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let mut session = configured_thread_session(ThreadId::new());
    session.model_provider_id = "openai".into();
    let defaults = chat.model_catalog.models().to_vec();
    let mut alternate = defaults[0].clone();
    alternate.model = "alternate-only".into();
    let alternate = vec![alternate];

    chat.handle_thread_session(session.clone());
    chat.open_model_popup();
    let stale = chat.model_popup_request_id.unwrap();
    let mut other = session.clone();
    other.thread_id = ThreadId::new();
    other.model_provider_id = "alternate".into();
    chat.handle_thread_session(other.clone());
    assert!(chat.model_popup_request_id.is_some());
    chat.open_model_popup();
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("Loading models"));
    assert_eq!(chat.model_catalog.provider(), Some("alternate"));
    let current = chat.model_popup_request_id.unwrap();
    assert!(chat.on_models_loaded(current, Ok(alternate.clone())));
    assert!(!chat.model_catalog.is_default_provider());
    assert_eq!(chat.model_catalog.default_models(), defaults);

    while events.try_recv().is_ok() {}
    chat.handle_thread_session(session.clone());
    assert!(chat.model_popup_request_id.is_none());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppEvent::SyncModelCatalog))
    );
    assert!(!chat.on_models_loaded(stale, Ok(alternate.clone())));
    assert_eq!(chat.model_catalog.models(), defaults);
    chat.handle_thread_session(other);
    assert_eq!(chat.model_catalog.models(), alternate);
    assert!(chat.model_popup_request_id.is_none());
    chat.open_model_popup();
    assert!(chat.model_popup_request_id.is_some());

    chat.clear_account_models(/*except_provider*/ None);
    assert!(chat.model_catalog.models().is_empty());
    chat.handle_thread_session(session);
    assert!(chat.model_catalog.models().is_empty());
}

#[tokio::test]
async fn first_remote_thread_checks_the_catalog_provider_not_the_local_default() {
    for provider in [Some("remote"), None] {
        let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
        chat.thread_params_mode = crate::ThreadParamsMode::Remote;
        chat.has_chatgpt_account = true;
        let mut preset = get_available_model(&chat, "gpt-5.5");
        chat.model_catalog = Arc::new(ModelCatalog::new(
            vec![preset.clone()],
            provider.map(str::to_owned),
        ));
        preset.description = "Updated model details".into();
        chat.refresh_account_scoped_models();
        let request = chat.model_popup_request_id.expect("startup refresh");
        let mut session = configured_thread_session(ThreadId::new());
        session.model_provider_id = provider
            .unwrap_or(&chat.config.model_provider_id)
            .to_owned();
        chat.handle_thread_session(session);

        assert_eq!(
            chat.on_models_loaded(request, Ok(vec![preset])),
            provider.is_some()
        );
    }
}

#[tokio::test]
async fn switching_threads_restarts_a_pending_refresh_for_the_same_provider() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    set_chatgpt_auth(&mut chat);
    chat.handle_thread_session(configured_thread_session(ThreadId::new()));
    let cached = chat.model_catalog.models().to_vec();
    assert!(!cached.is_empty());
    chat.refresh_account_scoped_models();
    let stale = chat.model_popup_request_id.unwrap();

    chat.handle_thread_session(configured_thread_session(ThreadId::new()));
    let current = chat.model_popup_request_id.expect("replacement refresh");
    assert_eq!(chat.model_catalog.models(), cached);
    let mut refreshed = cached;
    refreshed[0].description = "Updated model details".into();
    assert!(!chat.on_models_loaded(stale, Ok(refreshed.clone())));
    assert!(chat.on_models_loaded(current, Ok(refreshed.clone())));
    assert_eq!(chat.model_catalog.models(), refreshed);
}

#[tokio::test]
async fn legacy_remote_picker_keeps_the_server_catalog_unscoped() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_params_mode = crate::ThreadParamsMode::Remote;
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.model_catalog = Arc::new(ModelCatalog::new(
        vec![preset.clone()],
        /*provider*/ None,
    ));
    let mut session = configured_thread_session(ThreadId::new());
    session.model_provider_id = "alternate".into();
    chat.handle_thread_session(session);
    assert!(chat.welcome_models().is_none());
    chat.open_model_popup();
    assert_eq!(chat.model_catalog.provider(), None);
    assert_eq!(chat.model_catalog.models(), &[preset]);
    let popup = render_bottom_popup(&chat, /*width*/ 80);
    assert_chatwidget_snapshot!("unscoped_remote_model_picker", popup);
}

#[tokio::test]
async fn initial_session_catalog_refresh_restores_reasoning_shortcuts() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    set_chatgpt_auth(&mut chat);
    let presets = chat.model_catalog.models().to_vec();
    chat.clear_account_models(/*except_provider*/ None);
    chat.refresh_account_scoped_models();
    let stale = chat.model_popup_request_id.unwrap();

    let mut session = configured_thread_session(ThreadId::new());
    session.model = "gpt-5.5".into();
    session.reasoning_effort = Some(ReasoningEffortConfig::Medium);
    chat.handle_thread_session(session);
    assert!(!chat.on_models_loaded(stale, Ok(presets.clone())));
    let current = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::FetchModels { request_id } if request_id != stale => Some(request_id),
            _ => None,
        })
        .expect("replacement catalog request");
    assert!(chat.on_models_loaded(current, Ok(presets)));

    chat.handle_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::UpdateReasoningEffort(Some(ReasoningEffortConfig::High))
        ))
    );
}
