//! Catalog display names are presentation only; model selection retains wire slugs.

use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_replay_keeps_each_subagent_model_on_later_rows() {
    use codex_app_server_protocol::SubAgentActivityKind;
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("parent")).await;
    let mut preset = get_available_model(&chat, "gpt-5.5");
    preset.model = "provider-model".into();
    preset.display_name = "Neon xyz".into();
    set_test_model_catalog(&mut chat, vec![preset]);
    let first = ThreadId::new();
    let second = ThreadId::new();
    for (index, (thread, path, kind, model)) in [
        (
            first,
            "tooling_pr",
            SubAgentActivityKind::Started,
            Some("provider-model"),
        ),
        (
            second,
            "monitoring_pr",
            SubAgentActivityKind::Started,
            Some("other"),
        ),
        (first, "tooling_pr", SubAgentActivityKind::Completed, None),
        (
            ThreadId::new(),
            "legacy",
            SubAgentActivityKind::Completed,
            None,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        chat.replay_thread_item(
            ThreadItemPayload::SubAgentActivity {
                message: None,
                id: index.to_string(),
                kind,
                agent_thread_id: thread.to_string(),
                agent_path: format!("/root/{path}"),
                model: model.map(str::to_owned),
                reasoning_effort: None,
            },
            "turn".into(),
            ReplayKind::ThreadSnapshot,
        );
    }
    let rows = drain_insert_history(&mut events)
        .iter()
        .map(|lines| lines_to_single_string(lines))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rows.contains("Spawned Tooling pr [Neon xyz]"), "{rows}");
    assert!(rows.contains("Spawned Monitoring pr [other]"), "{rows}");
    assert!(rows.contains("Completed Tooling pr [Neon xyz]"), "{rows}");
    assert!(
        rows.contains("Completed Legacy") && !rows.contains("Legacy ["),
        "{rows}"
    );
}

#[tokio::test]
async fn model_command_popup_tracks_current_display_name() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("provider-model")).await;
    let mut preset = get_available_model(&chat, "gpt-5.5");
    preset.model = "provider-model".to_string();
    preset.display_name = "Custom Model".to_string();
    set_test_model_catalog(&mut chat, vec![preset]);
    chat.set_model("provider-model");
    chat.bottom_pane
        .set_composer_text("/m".into(), vec![], vec![]);
    let popup = render_bottom_popup(&chat, /*width*/ 100);
    assert!(popup.contains("Custom Model · choose model"), "{popup}");

    chat.set_model("other-model");
    let popup = render_bottom_popup(&chat, /*width*/ 100);
    assert!(popup.contains("other-model · choose model"));
    assert!(!popup.contains("Custom Model"));
}

#[tokio::test]
async fn custom_model_display_name_in_pickers_preserves_selection_slug() {
    let slug = "us.openai.gpt-5.6-luna";
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some(slug)).await;
    let preset = crate::app_server_session::model_preset_from_api_model(
        serde_json::from_value(serde_json::json!({
            "id": slug, "model": slug, "displayName": "GPT-5.6-Luna (US cross-region)",
            "description": "Custom provider model", "hidden": false,
            "supportedReasoningEfforts": [
                {"reasoningEffort": "low", "description": "Quick answers"},
                {"reasoningEffort": "high", "description": "Deeper reasoning"},
            ],
            "defaultReasoningEffort": "high", "isDefault": true,
        }))
        .unwrap(),
    );
    let mut auto = preset.clone();
    auto.id = "codex-auto-fast".to_string();
    auto.model = auto.id.clone();
    auto.display_name = "Auto Fast".to_string();
    set_test_model_catalog(&mut chat, vec![auto, preset.clone()]);
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));
    chat.open_model_popup_with_presets(chat.model_catalog.models().to_vec());
    assert_chatwidget_snapshot!(
        "custom_model_display_name_quick_picker",
        render_bottom_popup(&chat, /*width*/ 80)
    );
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(events.try_recv(), Ok(AppEvent::OpenAllModelsPopup));
    chat.open_all_models_popup();
    assert_chatwidget_snapshot!(
        "custom_model_display_name_all_models",
        render_bottom_popup(&chat, /*width*/ 80)
    );
    chat.handle_key_event(KeyCode::Enter.into());
    let selected =
        assert_matches!(events.try_recv(), Ok(AppEvent::OpenReasoningPopup { model }) => model);
    assert_eq!(selected, preset);
    chat.open_reasoning_popup(selected);
    assert_chatwidget_snapshot!(
        "custom_model_display_name_reasoning",
        render_bottom_popup(&chat, /*width*/ 80)
    );
    chat.handle_key_event(KeyCode::Enter.into());
    let persisted = assert_matches!(events.try_recv(), Ok(AppEvent::ApplyModelSelection { model, effort }) => (model, effort));
    assert_eq!(
        persisted,
        (slug.to_string(), Some(ReasoningEffortConfig::High))
    );
}

#[tokio::test]
async fn custom_model_display_name_in_status_line_and_fallback() {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    let slug = "us.openai.gpt-5.6-luna";
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some(slug)).await;
    let mut preset = get_available_model(&chat, "gpt-5.5");
    preset.model = slug.to_string();
    preset.display_name = "GPT-5.6 Luna".to_string();
    preset.show_in_picker = false;
    set_test_model_catalog(&mut chat, vec![preset]);
    chat.show_welcome_banner = false;
    chat.local_settings.tui.status_line = Some(vec![
        "model-name".to_string(),
        "model-with-reasoning".to_string(),
    ]);
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::High));
    chat.refresh_status_line();
    let width = 80;
    let mut terminal = Terminal::new(TestBackend::new(width, chat.desired_height(width)))
        .expect("create terminal");
    terminal
        .draw(|frame| chat.render(frame.area(), frame.buffer_mut()))
        .expect("draw model status line");
    assert_chatwidget_snapshot!(
        "custom_model_display_name_status_line",
        normalized_backend_snapshot(terminal.backend())
    );

    Arc::make_mut(&mut chat.model_catalog).set_models(Vec::new());
    assert_eq!(chat.model_display_name(), slug);
    chat.set_model(crate::model_catalog::LUNA_RESERVE_MODEL);
    assert_eq!(chat.model_display_name(), "Luna Reserve");
    chat.set_model("");
    assert_eq!(chat.model_display_name(), DEFAULT_MODEL_DISPLAY_NAME);
}
