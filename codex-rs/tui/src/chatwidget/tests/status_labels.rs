use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_status_line_labels_follow_selection_and_agent_switches() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("Neon")).await;
    chat.thread_id = Some(ThreadId::new());
    let mut provider = chat.config.model_provider.clone();
    provider.name = "Gemini".into();
    provider.env_key = Some("GEMINI_API_KEY".into());
    chat.config
        .model_providers
        .insert("gemini".into(), provider);
    chat.config.model_provider_id = "gemini".into();
    chat.set_active_agent_label(Some("Main [default]".into()));

    for (items, expected) in [
        ("provider model", Some("Gemini · Neon")),
        ("model", Some("Neon")),
        ("provider", Some("Gemini")),
        ("", None),
        (
            "model agent-label provider",
            Some("Neon · Main [default] · Gemini"),
        ),
    ] {
        chat.local_settings.tui.status_line =
            Some(items.split_whitespace().map(str::to_owned).collect());
        chat.refresh_status_line();
        assert_eq!(status_line_text(&chat).as_deref(), expected);
        let preview = chat
            .status_surface_preview_data()
            .status_line_for_items(chat.status_line_items_with_invalids().0.into_iter(), true)
            .map(|line| line.line.to_string());
        assert_eq!(preview.as_deref(), expected);
        if !items.contains("agent-label") {
            assert!(!render_bottom_popup(&chat, 100).contains("Main [default]"));
        }
    }
    chat.set_active_agent_label(Some("Robie [explorer]".into()));
    assert_eq!(
        status_line_text(&chat).as_deref(),
        Some("Neon · Robie [explorer] · Gemini")
    );
    chat.set_active_agent_label(None);
    assert_eq!(status_line_text(&chat).as_deref(), Some("Neon · Gemini"));
    chat.has_chatgpt_account = true;
    chat.config.model_provider_id = "openai".into();
    chat.handle_status_line_command_args("provider model-with-reasoning");
    assert!(
        status_line_text(&chat)
            .unwrap()
            .starts_with("ChatGPT · Neon ")
    );
    chat.handle_status_line_command_args("model-with-reasoning");
    assert!(status_line_text(&chat).unwrap().starts_with("Neon "));
}
