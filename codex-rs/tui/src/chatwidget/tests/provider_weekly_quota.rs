use super::*;
use crate::bottom_pane::StatusLineItem;
use codex_protocol::protocol::ProviderLimit;
use codex_protocol::protocol::ProviderRateLimits;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_weekly_limit_follows_the_active_provider() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.change_model_provider("work");
    let mut usage = snapshot(39.0);
    usage.limit_id = Some("work".into());
    usage.primary.as_mut().unwrap().window_duration_mins = Some(10080);
    chat.show_status(None);
    chat.on_provider_usage_read(&usage);
    let overview = render_bottom_popup_at_size(&chat, 100, 28);
    assert!(
        overview
            .lines()
            .any(|line| line.contains("Weekly limit") && line.contains("61% left")),
        "{overview}"
    );
    chat.handle_key_event(KeyCode::Esc.into());
    assert_eq!(
        chat.status_line_value_for_item(StatusLineItem::WeeklyLimit),
        Some("weekly 61% left".into())
    );

    chat.change_model_provider("personal");
    assert_eq!(
        chat.status_line_value_for_item(StatusLineItem::WeeklyLimit),
        None
    );
}

#[tokio::test]
async fn ag_weekly_limit_prefers_provider_quota_until_refresh_removes_it() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.change_model_provider("work");
    let mut usage = snapshot(2.0);
    usage.limit_id = Some("work".into());
    usage.primary.as_mut().unwrap().window_duration_mins = Some(300);
    usage.secondary = Some(RateLimitWindow {
        used_percent: 39,
        window_duration_mins: Some(10080),
        resets_at: None,
    });
    chat.on_provider_usage_read(&usage);
    chat.receive_provider_limits(ProviderRateLimits {
        provider: "work".into(),
        model: chat.current_model().to_owned(),
        tokens: Some(ProviderLimit {
            limit: Some(100),
            remaining: Some(75),
            resets_at_ms: None,
        }),
        ..Default::default()
    });
    assert_eq!(
        chat.status_line_value_for_item(StatusLineItem::WeeklyLimit),
        Some("weekly 61% left".into())
    );

    usage.secondary.as_mut().unwrap().window_duration_mins = Some(1440);
    chat.on_provider_usage_read(&usage);
    assert_eq!(
        chat.status_line_value_for_item(StatusLineItem::WeeklyLimit),
        Some("Text limit 75% left".into())
    );
}
