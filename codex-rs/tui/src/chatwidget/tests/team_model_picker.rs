use super::*;
use crate::app_event::PickerProvider;
use crate::chatwidget::provider_models::PROVIDER_MODELS_VIEW_ID;
use crate::chatwidget::provider_models::team::TEAM_ADVANCED_VIEW_ID;
use crate::chatwidget::provider_models::team::TEAM_MODELS_VIEW_ID;
use crate::chatwidget::provider_models::team::TEAM_REASONING_VIEW_ID;
use codex_config::config_toml::delegation::TeamTarget;
use codex_protocol::openai_models::ReasoningEffortPreset;
use codex_protocol::protocol::MultiAgentVersion;
use codex_settings::subagent::TeamRole;

fn provider(id: &str, name: &str, group: Option<&str>) -> PickerProvider {
    PickerProvider {
        id: id.to_owned(),
        name: name.to_owned(),
        account: group.map(|group| (group.to_owned(), name.to_owned())),
    }
}

fn enter(chat: &mut ChatWidget, events: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>) {
    chat.handle_key_event(KeyCode::Enter.into());
    while let Ok(event) = events.try_recv() {
        match event {
            AppEvent::OpenProviderPage {
                request_id,
                parent,
                page,
            } => {
                chat.open_provider_page(request_id, parent, page);
                return;
            }
            AppEvent::TeamModelReasoning {
                request_id,
                parent,
                provider,
                model,
                advanced,
            } => {
                chat.open_team_model_reasoning(request_id, parent, provider, model, advanced);
                return;
            }
            other => assert_chat_model_unchanged(other),
        }
    }
}

fn assert_chat_model_unchanged(event: AppEvent) {
    assert!(!matches!(
        event,
        AppEvent::SelectProviderModel { .. }
            | AppEvent::SelectSessionModel { .. }
            | AppEvent::ApplyModelSelection { .. }
            | AppEvent::PersistModelSelection { .. }
            | AppEvent::InsertHistoryCell(_)
    ));
}

#[tokio::test]
async fn ag_team_picker_restores_search_on_back_and_accepts_the_draft_effort() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let chat_model = chat.selected_model_and_effort();
    let chat_provider = chat.config.model_provider_id.clone();
    let mut model = get_available_model(&chat, "gpt-5.5");
    model.id = "draft-search-id".into();
    model.model = "draft-model".into();
    model.display_name = "Draft Model".into();
    model.default_reasoning_effort = ReasoningEffortConfig::Medium;
    model.supported_reasoning_efforts = [
        ReasoningEffortConfig::Medium,
        ReasoningEffortConfig::High,
        ReasoningEffortConfig::Max,
        ReasoningEffortConfig::Ultra,
    ]
    .into_iter()
    .map(|effort| ReasoningEffortPreset {
        effort,
        description: String::new(),
    })
    .collect();
    let mut disabled = model.clone();
    disabled.model = "disabled-model".into();
    disabled.display_name = "Disabled Model".into();
    disabled.multi_agent_version = Some(MultiAgentVersion::Disabled);
    let mut hidden = model.clone();
    hidden.model = "hidden-model".into();
    hidden.display_name = "Hidden Model".into();
    hidden.show_in_picker = false;
    let draft = TeamTarget {
        provider: "work".into(),
        model: model.model.clone(),
        reasoning_effort: Some(ReasoningEffortConfig::Ultra),
    };
    let picked = Arc::new(std::sync::Mutex::new(None));
    let picked_target = picked.clone();
    chat.open_team_model_picker(
        TeamRole::Coordinator,
        Some(draft.clone()),
        move |target, _| *picked_target.lock().unwrap() = Some(target),
        |_| panic!("accepting a draft never cancels the editor"),
    );
    let request = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::FetchTeamModelProviders { request_id } => Some(request_id),
            _ => None,
        })
        .unwrap();
    chat.on_picker_providers(
        request,
        vec![
            provider("openai", "OpenAI", None),
            provider("home", "Personal", Some("Gemini")),
            provider("work", "Work", Some("Gemini")),
        ],
    );
    chat.on_picker_models(request, "openai".into(), Ok(vec![model.clone()]));
    chat.on_picker_models(
        request,
        "work".into(),
        Ok(vec![model.clone(), disabled, hidden]),
    );
    chat.on_picker_models(request, "home".into(), Ok(vec![model]));
    assert_eq!(
        chat.bottom_pane
            .selected_index_for_present_view(TEAM_MODELS_VIEW_ID),
        Some(1)
    );
    enter(&mut chat, &mut events);
    assert!(render_bottom_popup(&chat, 120).contains("Select Account"));
    enter(&mut chat, &mut events);
    let rendered = render_bottom_popup(&chat, 120);
    assert!(
        rendered.contains("Gemini › Work › Select Model"),
        "{rendered}"
    );
    assert!(rendered.contains("Draft Model"), "{rendered}");
    assert!(rendered.contains("assigns tasks"), "{rendered}");
    assert!(
        !rendered.contains("Disabled Model") && !rendered.contains("Hidden Model"),
        "{rendered}"
    );
    for character in "search-id".chars() {
        chat.handle_key_event(KeyCode::Char(character).into());
    }
    enter(&mut chat, &mut events);
    let effort = render_bottom_popup(&chat, 60);
    assert!(
        effort.contains("coordinator") && effort.contains("Back"),
        "{effort}"
    );
    assert_eq!(
        chat.bottom_pane
            .selected_index_for_present_view(TEAM_REASONING_VIEW_ID),
        Some(2)
    );
    enter(&mut chat, &mut events);
    assert_eq!(
        chat.bottom_pane
            .selected_index_for_present_view(TEAM_ADVANCED_VIEW_ID),
        Some(1)
    );
    chat.handle_key_event(KeyCode::Down.into());
    enter(&mut chat, &mut events);
    assert_eq!(
        chat.bottom_pane
            .selected_index_for_present_view(TEAM_REASONING_VIEW_ID),
        Some(2)
    );
    chat.handle_key_event(KeyCode::Esc.into());
    assert_eq!(
        chat.bottom_pane.active_view_id(),
        Some(PROVIDER_MODELS_VIEW_ID)
    );
    assert!(render_bottom_popup(&chat, 120).contains("search-id"));
    assert!(picked.lock().unwrap().is_none());
    enter(&mut chat, &mut events);
    enter(&mut chat, &mut events);
    enter(&mut chat, &mut events);
    assert_eq!(*picked.lock().unwrap(), Some(draft));
    assert!(chat.no_modal_or_popup_active());
    assert_eq!(chat.selected_model_and_effort(), chat_model);
    assert_eq!(chat.config.model_provider_id, chat_provider);
}

#[tokio::test]
async fn ag_team_picker_back_or_escape_cancels_and_provider_default_leaves_effort_unset() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut model = get_available_model(&chat, "gpt-5.5");
    model.supported_reasoning_efforts.clear();
    for exit_key in [KeyCode::Down, KeyCode::Esc, KeyCode::Enter] {
        let pick = log.clone();
        let cancel = log.clone();
        chat.open_team_model_picker(
            TeamRole::Subagent,
            None,
            move |target, _| pick.lock().unwrap().push(Some(target)),
            move |_| cancel.lock().unwrap().push(None),
        );
        let request = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                AppEvent::FetchTeamModelProviders { request_id } => Some(request_id),
                _ => None,
            })
            .unwrap();
        chat.on_picker_providers(request, vec![provider("work", "Work", None)]);
        chat.on_picker_models(request, "work".into(), Ok(vec![model.clone()]));
        let models = render_bottom_popup(&chat, 60);
        assert!(
            models.contains("subagent") && models.contains("Back"),
            "{models}"
        );
        chat.handle_key_event(exit_key.into());
        if exit_key == KeyCode::Down {
            chat.handle_key_event(KeyCode::Enter.into());
        }
        assert!(chat.no_modal_or_popup_active());
    }
    assert_eq!(
        *log.lock().unwrap(),
        [
            None,
            None,
            Some(TeamTarget {
                provider: "work".into(),
                model: model.model,
                reasoning_effort: None,
            })
        ]
    );
}
