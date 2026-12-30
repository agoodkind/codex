//! [ag] Keep shortcut changes local to the running chat.

use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_running_model_switch_clears_the_previous_reasoning_heading() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.on_task_started();
    handle_agent_reasoning_started(&mut chat, "first");
    chat.on_agent_reasoning_delta("Reading files".to_owned());
    assert_eq!(
        chat.bottom_pane.status_widget().unwrap().header(),
        "Reading files"
    );
    chat.finish_replaced_reply();
    assert_eq!(
        chat.bottom_pane.status_widget().unwrap().header(),
        "Working"
    );
}

#[tokio::test]
async fn ag_running_shortcuts_request_session_changes_before_updating_the_display() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    chat.set_reasoning_effort(Some(ReasoningEffortConfig::Medium));
    handle_turn_started(&mut chat, "active");
    assert!(chat.requires_session_model_selection());
    chat.handle_key_event(KeyEvent::new(KeyCode::Char('.'), KeyModifiers::ALT));
    set_fast_mode_test_catalog_for_models(&mut chat, "gpt-5.5", "gpt-5.2");
    chat.set_feature_enabled(Feature::FastMode, true);
    assert!(chat.can_toggle_fast_mode_from_keybinding());
    chat.toggle_fast_mode_from_ui();

    let mut changes = Vec::new();
    while let Ok(event) = events.try_recv() {
        let event = match event {
            AppEvent::ScopedModelPicker { event, .. } => *event,
            other => other,
        };
        match event {
            AppEvent::SelectSessionModel {
                model,
                effort,
                service_tier,
            } => {
                assert_eq!(model, "gpt-5.5");
                changes.push((effort, service_tier));
            }
            AppEvent::PersistServiceTierSelection { .. }
            | AppEvent::PersistModelSelection { .. } => {
                panic!("a shortcut changed the default for new chats")
            }
            _ => {}
        }
    }
    assert_eq!(
        changes,
        vec![
            (Some(ReasoningEffortConfig::High), None),
            (
                Some(ReasoningEffortConfig::Medium),
                Some(ServiceTier::Fast.request_value().to_owned())
            ),
        ]
    );
    assert_eq!(chat.current_service_tier(), None);
    assert_eq!(
        chat.current_reasoning_effort(),
        Some(ReasoningEffortConfig::Medium)
    );
}
