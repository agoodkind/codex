use super::*;
use crate::chatwidget::ThreadUsageOutcome;
use crate::status::ProviderSection;
use assert_matches::assert_matches;
use codex_app_server_protocol::ThreadUsage;
use codex_app_server_protocol::ThreadUsageBreakdownGroup;
use codex_utils_path_uri::PathUri;

fn report(chat: &ChatWidget) -> Arc<StatusReport> {
    chat.active_status.upgrade().unwrap()
}

#[tokio::test]
async fn ag_status_keeps_other_provider_limits_off_overview_and_copies_the_selected_provider() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.show_status(None);
    let status = report(&chat);
    let limits = [crate::status::rate_limit_snapshot_display(
        &snapshot(30.0),
        chrono::Local::now(),
    )];
    status.finish_rate_limit_refresh(&limits, None, chrono::Local::now());
    let section = |name: &str, fields| ProviderSection {
        id: name.into(),
        name: name.into(),
        active: name == "Clyde",
        group_account: None,
        fields,
    };
    let sections = |remaining: &str| {
        vec![
            section("Clyde", vec![("Request limit".into(), "98% left".into())]),
            section("ChatGPT", crate::status::provider_limit_rows(&limits)),
            section("Other", vec![("Request limit".into(), remaining.into())]),
        ]
    };
    status.set_provider_sections(sections("75% left"), true);
    let overview = render_bottom_popup(&chat, 100);
    assert!(overview.contains("98% left"), "{overview}");
    assert!(!overview.contains("70% left") && !overview.contains("75% left"));

    chat.handle_key_event(KeyCode::Left.into());
    let providers = render_bottom_popup(&chat, 100);
    for expected in [
        "Providers",
        "Clyde",
        "ChatGPT",
        "70% left",
        "Other",
        "75% left",
    ] {
        assert!(providers.contains(expected), "{providers}");
    }
    chat.handle_key_event(KeyCode::End.into());
    status.set_provider_sections(sections("60% left"), true);
    let bottom = render_bottom_popup_at_size(&chat, 42, 9);
    assert!(bottom.contains("60% left"), "{bottom}");
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(
        std::iter::from_fn(|| events.try_recv().ok())
            .find(|event| matches!(event, AppEvent::CopySelection { .. })),
        Some(AppEvent::CopySelection { text, .. }) if text.as_ref() == "60% left"
    );
    assert!(status.copy_text().contains("60% left"));
}

#[tokio::test]
async fn ag_status_groups_accounts_without_combining_usage() {
    use crate::app_event::RateLimitReadError;
    use codex_app_server_protocol::GetAccountRateLimitsResponse;
    use codex_model_provider_info::ModelProviderInfo;

    let (mut chat, mut events, _) = make_chatwidget_manual(None).await;
    set_chatgpt_auth(&mut chat);
    chat.thread_id = Some(ThreadId::new());
    for (id, group, account) in [
        ("a", "Beta", "Team"),
        ("b", "Alpha", "Team"),
        ("c", "Beta", "Personal"),
    ] {
        chat.config.model_providers.insert(
            id.into(),
            ModelProviderInfo {
                name: format!("Full name {id}"),
                group: Some(group.into()),
                account: Some(account.into()),
                usage_url: Some(format!("https://{id}.example.com/v1/usage/me").into()),
                ..Default::default()
            },
        );
    }
    let weekly = |id: &str, used: i32| -> GetAccountRateLimitsResponse {
        serde_json::from_value(serde_json::json!({"rateLimits": {
            "limitId": id, "limitName": format!("Full name {id}"),
            "secondary": {"usedPercent": used, "windowDurationMins": 10080}
        }}))
        .unwrap()
    };
    chat.show_status(None);
    let requests = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            AppEvent::ReadProviderUsage {
                request_id,
                provider_id,
            } => Some((provider_id, request_id)),
            _ => None,
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    chat.finish_provider_status(requests["c"], "c".into(), Ok(weekly("c", 23)));
    chat.finish_provider_status(requests["b"], "b".into(), Ok(weekly("b", 62)));
    chat.finish_provider_status(
        requests["a"],
        "a".into(),
        Err(RateLimitReadError::UsageUnavailable),
    );
    chat.handle_key_event(KeyCode::Left.into());
    let wide = render_bottom_popup_at_size(&chat, 110, 36);
    let (first, rest) = wide.split_once("Alpha").expect("first group");
    assert!(first.contains("ChatGPT (active)"), "{wide}");
    let (alpha, beta) = rest.split_once("Beta").expect("second group");
    assert!(
        alpha.contains("Team") && alpha.contains("38% left"),
        "{wide}"
    );
    let (personal, team) = beta.split_once("Team").expect("second Beta account");
    assert!(
        personal.contains("Personal") && personal.contains("77% left"),
        "{wide}"
    );
    assert!(team.contains("Could not refresh"), "{wide}");
    assert_eq!(wide.matches("Weekly limit").count(), 2, "{wide}");
    assert!(!wide.contains("Full name"), "{wide}");
    let copy = report(&chat).copy_text();
    assert_eq!(copy.matches("\nBeta\n").count(), 1, "{copy}");
    assert_eq!(copy.matches("\n  Team\n").count(), 2, "{copy}");

    chat.change_model_provider("a");
    chat.config.model_providers.remove("b");
    chat.show_status(None);
    chat.on_provider_usage_read(&weekly("a", 10).rate_limits);
    chat.finish_provider_status(requests["c"], "c".into(), Ok(weekly("c", 99)));
    let overview = render_bottom_popup_at_size(&chat, 100, 28);
    assert!(overview.contains("Full name a (active)"), "{overview}");
    chat.handle_key_event(KeyCode::Left.into());
    let narrow = render_bottom_popup_at_size(&chat, 42, 34);
    assert!(
        !narrow.contains("Alpha") && !narrow.contains("1% left"),
        "{narrow}"
    );
    let (active, sibling) = narrow.split_once("Personal").expect("sibling");
    assert!(
        active
            .lines()
            .any(|line| line.contains("Weekly limit") && line.contains("90% left")),
        "{narrow}"
    );
    assert!(wide.contains('█'), "{wide}");
    assert!(
        active.contains("Team (active)") && active.contains("90% left"),
        "{narrow}"
    );
    assert!(sibling.contains("ChatGPT"), "{narrow}");

    chat.change_model_provider("openai");
    chat.show_status(None);
    chat.config.model_providers.remove("a");
    chat.config.model_providers.remove("c");
    let refresh = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            AppEvent::ReadProviderUsage {
                request_id,
                provider_id,
            } if provider_id == "a" => Some(request_id),
            _ => None,
        })
        .last()
        .expect("pending read for the removed account");
    chat.finish_provider_status(refresh, "a".into(), Ok(weekly("a", 4)));
    assert!(!report(&chat).tab_titles().contains(&"Providers"));
}

#[tokio::test]
async fn ag_status_omits_empty_inactive_builtin_account() {
    use crate::app_event::RateLimitReadError;
    let (mut chat, mut events, _) = make_chatwidget_manual(None).await;
    chat.config.model_providers.insert(
        "work".into(),
        codex_model_provider_info::ModelProviderInfo {
            name: "Lab (Work)".into(),
            group: Some("Lab".into()),
            account: Some("Work".into()),
            ..Default::default()
        },
    );
    chat.change_model_provider("work");
    chat.has_chatgpt_account = false;
    chat.show_status(None);
    while let Ok(event) = events.try_recv() {
        if let AppEvent::ReadProviderUsage {
            request_id,
            provider_id,
        } = event
        {
            chat.finish_provider_status(
                request_id,
                provider_id,
                Err(RateLimitReadError::UsageUnavailable),
            );
        }
    }
    chat.handle_key_event(KeyCode::Left.into());
    let providers = render_bottom_popup(&chat, 96);
    assert!(providers.contains("Work (active)"), "{providers}");
    assert!(!providers.contains("OpenAI"), "{providers}");
}

#[tokio::test]
async fn ag_status_keeps_provider_selection_after_group_reordering() {
    let (mut chat, mut events, _) = make_chatwidget_manual(None).await;
    chat.show_status(None);
    let status = report(&chat);
    let account = |id: &str, label: &str, value: &str| ProviderSection {
        id: id.into(),
        name: "Same full name".into(),
        active: false,
        group_account: Some(("Cloud".into(), label.into())),
        fields: vec![("Weekly limit".into(), value.into())],
    };
    status.set_provider_sections(
        vec![
            account("b", "Work", "75% left"),
            account("a", "Work", "50% left"),
        ],
        false,
    );
    chat.handle_key_event(KeyCode::Left.into());
    let providers = render_bottom_popup(&chat, 96);
    let (first, last) = providers.split_once("Work (b)").expect("second ID");
    assert!(
        first.contains("Work (a)") && last.contains("75% left"),
        "{providers}"
    );
    chat.handle_key_event(KeyCode::End.into());
    status.set_provider_sections(
        vec![
            account("a", "Work", "49% left"),
            account("b", "Home", "74% left"),
        ],
        false,
    );
    let short = render_bottom_popup_at_size(&chat, 42, 9);
    assert!(short.contains("74% left"), "{short}");
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(
        std::iter::from_fn(|| events.try_recv().ok())
            .find(|event| matches!(event, AppEvent::CopySelection { .. })),
        Some(AppEvent::CopySelection { text, .. }) if text.as_ref() == "74% left"
    );
}

#[tokio::test]
async fn ag_status_shows_quota_windows_for_configured_providers() {
    use crate::app_event::RateLimitReadError;
    use codex_app_server_protocol::GetAccountRateLimitsResponse;
    use codex_model_provider_info::ModelProviderInfo;

    let (mut chat, mut events, _) = make_chatwidget_manual(None).await;
    set_chatgpt_auth(&mut chat);
    chat.thread_id = Some(ThreadId::new());
    for id in ["personal", "work"] {
        chat.config.model_providers.insert(
            id.into(),
            ModelProviderInfo {
                name: format!("Team ({id})"),
                usage_url: Some(format!("https://{id}.example.com/v1/usage/me").into()),
                ..Default::default()
            },
        );
    }
    let usage = |id: &str, short: i32, weekly: i32| -> GetAccountRateLimitsResponse {
        serde_json::from_value(serde_json::json!({
            "rateLimits": {
                "limitId": id, "limitName": format!("Team ({id})"),
                "primary": {"usedPercent": short, "windowDurationMins": 300},
                "secondary": {"usedPercent": weekly, "windowDurationMins": 10080}
            }
        }))
        .unwrap()
    };
    chat.show_status(None);
    let mut refresh = None;
    for event in std::iter::from_fn(|| events.try_recv().ok()) {
        if let AppEvent::ReadProviderUsage {
            request_id,
            provider_id,
        } = event
        {
            let result = match provider_id.as_str() {
                "personal" => usage("personal", 3, 95),
                "work" => usage("work", 20, 40),
                _ => continue,
            };
            refresh = Some(request_id);
            chat.finish_provider_status(request_id, provider_id, Ok(result));
        }
    }
    chat.handle_key_event(KeyCode::Left.into());
    let providers = render_bottom_popup_at_size(&chat, 110, 28);
    for label in ["5h limit", "Weekly limit"] {
        assert_eq!(providers.matches(label).count(), 2, "{providers}");
    }
    let (personal, work) = providers.split_once("Team (work)").expect("work quota");
    assert_eq!(
        personal.matches("Team (personal)").count(),
        1,
        "{providers}"
    );
    assert!(
        personal.contains("97% left") && personal.contains("5% left"),
        "{providers}"
    );
    assert!(
        work.contains("80% left") && work.contains("60% left"),
        "{providers}"
    );
    let refresh = refresh.unwrap();
    chat.finish_provider_status(
        refresh,
        "personal".into(),
        Err(RateLimitReadError::UsageUnavailable),
    );
    let failed = render_bottom_popup_at_size(&chat, 110, 28);
    assert!(
        failed.contains("Could not refresh") && failed.contains("60% left"),
        "{failed}"
    );

    chat.change_model_provider("work");
    let request_id = uuid::Uuid::new_v4();
    chat.show_status(Some(request_id));
    chat.on_provider_usage_read(&usage("work", 16, 42).rate_limits);
    chat.finish_status_rate_limit_refresh(request_id, Vec::new());
    chat.finish_provider_status(
        refresh,
        "work".into(),
        Err(RateLimitReadError::UsageUnavailable),
    );
    let overview = render_bottom_popup_at_size(&chat, 110, 28);
    assert!(overview.contains("Team (work) (active)"), "{overview}");
    assert!(
        overview.contains("84% left") && overview.contains("58% left"),
        "{overview}"
    );
    assert!(!overview.contains("Team (personal)"), "{overview}");

    let mut latest = usage("work", 16, 42).rate_limits;
    latest.secondary = None;
    chat.on_provider_usage_read(&latest);
    chat.on_rolling_rate_limit_snapshot(usage("work", 99, 99).rate_limits);
    chat.config.model_providers.remove("personal");
    chat.show_status(None);
    chat.handle_key_event(KeyCode::Left.into());
    let providers = render_bottom_popup_at_size(&chat, 110, 28);
    assert!(!providers.contains("Team (personal)"), "{providers}");
    assert!(!providers.contains("Weekly limit"), "{providers}");
    assert!(providers.contains("84% left"), "{providers}");
}

#[tokio::test]
async fn status_command_renders_immediately_and_refreshes_rate_limits_for_chatgpt_auth() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);

    chat.dispatch_command(SlashCommand::Status);

    let rendered = render_bottom_popup(&chat, /*width*/ 80);
    assert!(rendered.contains("Session status"));
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshRateLimits {
            origin: RateLimitRefreshOrigin::StatusCommand { request_id },
        }) => request_id,
        other => panic!("expected rate-limit refresh request, got {other:?}"),
    };
    chat.finish_status_rate_limit_refresh(request_id, Vec::new());
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("data not available yet"));
}

#[tokio::test]
async fn status_command_refresh_updates_cached_limits_for_future_status_outputs() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    chat.status_account_display = Some(crate::status::StatusAccountDisplay::ChatGpt {
        email: Some("user@example.com".into()),
        plan: Some("Plus".into()),
        workspace: None,
    });

    chat.dispatch_command(SlashCommand::Status);

    assert!(report(&chat).copy_text().contains("(Plus)"));
    let first_request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshRateLimits {
            origin: RateLimitRefreshOrigin::StatusCommand { request_id },
        }) => request_id,
        other => panic!("expected rate-limit refresh request, got {other:?}"),
    };

    let mut limits = snapshot(/*percent*/ 92.0);
    limits.plan_type = Some(PlanType::Pro);
    chat.finish_status_rate_limit_refresh(first_request_id, vec![limits]);
    drain_insert_history(&mut rx);

    chat.handle_key_event(KeyCode::Char('c').into());
    assert_matches!(
        rx.try_recv(),
        Ok(AppEvent::CopySelection { text, label, .. })
            if label == "Whole status" && text.contains("8% left") && text.contains("user@example.com (Pro 200)")
    );
    chat.handle_key_event(KeyCode::Esc.into());

    // A streamed reading must not replace the authoritative ChatGPT account read.
    chat.on_rolling_rate_limit_snapshot(snapshot(/*percent*/ 25.0));
    chat.dispatch_command(SlashCommand::Status);
    let refreshed = report(&chat).copy_text();
    insta::assert_snapshot!(
        refreshed.lines().find_map(|line| line.trim().strip_prefix("Account:")).unwrap().trim(),
        @"user@example.com (Pro 200)"
    );
    assert!(
        refreshed.contains("8% left"),
        "expected a future /status output to use refreshed cached limits, got: {refreshed}"
    );
    let AppEvent::RefreshRateLimits {
        origin: RateLimitRefreshOrigin::StatusCommand { request_id },
    } = rx.try_recv().unwrap()
    else {
        panic!("expected a second status refresh");
    };
    let mut limits = snapshot(/*percent*/ 93.0);
    limits.plan_type = Some(PlanType::Pro);
    chat.finish_status_rate_limit_refresh(request_id, vec![limits]);
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("7% left"));
}

#[tokio::test]
async fn status_command_renders_immediately_without_rate_limit_refresh() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    // A custom provider can use the saved API key through the OpenAI auth path.
    chat.config.model_provider_id = "custom".into();
    chat.config
        .model_providers
        .insert("custom".into(), chat.config.model_provider.clone());
    chat.status_account_display = Some(StatusAccountDisplay::ApiKey);
    chat.on_rolling_rate_limit_snapshot(snapshot(/*percent*/ 25.0));

    chat.dispatch_command(SlashCommand::Status);

    assert!(report(&chat).copy_text().contains("75% left"));
    assert!(
        !std::iter::from_fn(|| rx.try_recv().ok())
            .any(|event| matches!(event, AppEvent::RefreshRateLimits { .. })),
        "non-ChatGPT sessions should not request a rate-limit refresh for /status"
    );
}

#[tokio::test]
async fn status_command_uses_catalog_default_reasoning_when_config_empty() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.config.model_reasoning_effort = None;

    chat.dispatch_command(SlashCommand::Status);

    let rendered = render_bottom_popup(&chat, /*width*/ 120);
    assert!(
        rendered.contains("GPT-5.5 (reasoning medium, summaries auto)"),
        "expected /status to render the catalog default reasoning effort, got: {rendered}"
    );
}

#[tokio::test]
async fn status_command_renders_native_and_foreign_instruction_sources() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let (foreign_source, foreign_display) = if cfg!(windows) {
        (
            PathUri::parse("file:///remote/AGENTS.md").expect("POSIX instruction source"),
            "/remote/AGENTS.md",
        )
    } else {
        (
            PathUri::parse("file:///C:/remote/AGENTS.md").expect("Windows instruction source"),
            r"C:\remote\AGENTS.md",
        )
    };
    chat.instruction_source_paths = vec![
        PathUri::from_abs_path(&chat.config.cwd.join("AGENTS.md")),
        foreign_source,
    ];

    chat.dispatch_command(SlashCommand::Status);

    chat.handle_key_event(KeyEvent::from(KeyCode::Right));
    let rendered = render_bottom_popup(&chat, /*width*/ 120);
    assert!(
        rendered.contains(&format!("AGENTS.md, {foreign_display}")),
        "expected /status to show native-relative and environment-native foreign paths, got: {rendered}"
    );
    assert!(
        !rendered.contains("Agents.md  <none>"),
        "expected /status to avoid stale <none> when app-server provided instruction sources, got: {rendered}"
    );
}

#[tokio::test]
async fn status_command_overlapping_refreshes_finish_only_the_matching_report() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);

    chat.dispatch_command(SlashCommand::Status);

    let first_request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshRateLimits {
            origin: RateLimitRefreshOrigin::StatusCommand { request_id },
        }) => request_id,
        other => panic!("expected first refresh request, got {other:?}"),
    };

    chat.dispatch_command(SlashCommand::Status);
    let second = report(&chat);
    let second_request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshRateLimits {
            origin: RateLimitRefreshOrigin::StatusCommand { request_id },
        }) => request_id,
        other => panic!("expected second refresh request, got {other:?}"),
    };

    assert_ne!(first_request_id, second_request_id);
    let before = second.copy_text();
    chat.finish_status_rate_limit_refresh(first_request_id, Vec::new());
    assert_eq!(before, second.copy_text());
    pretty_assertions::assert_eq!(chat.pending_status_quota.len(), 1);

    chat.finish_status_rate_limit_refresh(second_request_id, vec![snapshot(/*percent*/ 92.0)]);
    assert!(chat.pending_status_quota.is_empty());
}

#[tokio::test]
async fn account_update_rejects_stale_status_rate_limit_snapshots() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    chat.dispatch_command(SlashCommand::Status);
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshRateLimits {
            origin: RateLimitRefreshOrigin::StatusCommand { request_id },
        }) => request_id,
        other => panic!("expected status refresh request, got {other:?}"),
    };

    chat.update_account_state(
        /*status_account_display*/ None, /*plan_type*/ None,
        /*has_chatgpt_account*/ true, /*has_codex_backend_auth*/ true,
    );
    chat.finish_status_rate_limit_refresh(request_id, vec![snapshot(/*percent*/ 92.0)]);

    assert!(chat.rate_limit_snapshots_by_limit_id.is_empty());
}

#[tokio::test]
async fn reopened_status_gets_pending_thread_usage_without_status_line() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let thread_id =
        ThreadId::from_string("019fc8ab-1fb2-7000-8000-000000000001").expect("valid thread id");
    chat.thread_id = Some(thread_id);
    chat.plan_type = Some(PlanType::Business);

    chat.dispatch_command(SlashCommand::Status);

    let first = chat.active_status.clone();
    chat.dispatch_command(SlashCommand::Status);
    assert!(first.upgrade().is_none());
    assert!(!report(&chat).copy_text().contains("Thread usage"));

    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage {
            thread_id: requested_thread_id,
            request_id,
        }) => {
            assert_eq!(requested_thread_id, thread_id);
            request_id
        }
        event => panic!("expected /status to request thread usage, got {event:?}"),
    };
    drain_insert_history(&mut rx);
    assert!(chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 50_000_000,
            estimated_usage_usd_micros: Some(1_820_000),
            groups: vec![
                ThreadUsageBreakdownGroup {
                    model: Some("gpt-5.4".to_string()),
                    reasoning_effort: Some("high".to_string()),
                    speed: Some("fast".to_string()),
                    estimated_usage_credits_micros: 40_000_000,
                    net_new_input_tokens: Some(80),
                    cached_input_tokens: Some(20),
                    input_tokens: Some(100),
                    output_tokens: Some(40),
                    total_tokens: Some(140),
                },
                ThreadUsageBreakdownGroup {
                    model: Some("gpt-5-mini".to_string()),
                    reasoning_effort: Some("medium".to_string()),
                    speed: Some("standard".to_string()),
                    estimated_usage_credits_micros: 10_000_000,
                    net_new_input_tokens: Some(15),
                    cached_input_tokens: Some(5),
                    input_tokens: Some(20),
                    output_tokens: Some(10),
                    total_tokens: Some(30),
                },
            ],
        })),
    ));

    let settled = report(&chat).copy_text();
    assert!(settled.contains("50 credits · ~$1.82"));
    assert!(settled.contains("GPT-5.4 80%, GPT-5 Mini 20%"));
    assert!(drain_insert_history(&mut rx).is_empty());
    chat.dispatch_command(SlashCommand::Status);
    let cell = report(&chat);
    let rendered = normalize_snapshot_paths(cell.copy_text());
    assert!(rendered.contains("50 credits · ~$1.82"));
    assert!(rendered.contains("GPT-5.4 80%, GPT-5 Mini 20%"));
    assert!(rendered.contains("Medium 20%, High 80%"));
    assert!(rendered.contains("Fast mode 80%, Standard 20%"));
    assert!(rendered.contains("120 input (25 cached) + 50 output"));
    assert!(
        rendered.find("Limits:") < rendered.find("Thread usage:"),
        "account limits should appear above the thread usage group: {rendered}"
    );
    let thread_usage = rendered
        .lines()
        .skip_while(|line| !line.contains("Thread usage:"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_chatwidget_snapshot!("status_command_estimated_thread_usage", thread_usage);
}

#[tokio::test]
async fn status_command_omits_thread_usage_for_unsupported_plans() {
    for plan_type in [
        Some(PlanType::Enterprise),
        Some(PlanType::Pro),
        Some(PlanType::Edu),
        Some(PlanType::SelfServeBusinessUsageBased),
        Some(PlanType::Unknown),
        None,
    ] {
        let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
        set_chatgpt_auth(&mut chat);
        chat.thread_id = Some(ThreadId::new());
        chat.plan_type = plan_type;

        chat.dispatch_command(SlashCommand::Status);

        let rendered = report(&chat).copy_text();
        assert!(!rendered.contains("Thread usage"));
        assert!(
            !std::iter::from_fn(|| rx.try_recv().ok())
                .any(|event| matches!(event, AppEvent::RefreshThreadUsage { .. })),
            "unsupported plan {plan_type:?} must not request thread usage",
        );
    }
}

#[tokio::test]
async fn status_command_stays_visible_and_updates_after_thread_usage_retry() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.plan_type = Some(PlanType::Business);

    chat.dispatch_command(SlashCommand::Status);
    let first = chat.active_status.clone();
    assert!(!report(&chat).copy_text().contains("Thread usage"));
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected thread usage request, got {event:?}"),
    };
    while rx.try_recv().is_ok() {}
    assert!(chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Err("thread usage temporarily unavailable".to_string()),
    ));
    assert!(drain_insert_history(&mut rx).is_empty());

    chat.dispatch_command(SlashCommand::Status);
    assert!(first.upgrade().is_none());
    let retry_request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected thread usage retry, got {event:?}"),
    };
    assert!(chat.finish_thread_usage_refresh(
        thread_id,
        retry_request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 50_000_000,
            estimated_usage_usd_micros: Some(1_820_000),
            groups: Vec::new(),
        })),
    ));

    assert!(report(&chat).copy_text().contains("50 credits · ~$1.82"));
}

#[tokio::test]
async fn status_command_renders_credits_and_breakdowns_without_usd_estimate() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.plan_type = Some(PlanType::Business);

    chat.dispatch_command(SlashCommand::Status);
    let first_cell = report(&chat);
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected thread usage request, got {event:?}"),
    };
    drain_insert_history(&mut rx);
    assert!(chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 50_000_000,
            estimated_usage_usd_micros: None,
            groups: vec![ThreadUsageBreakdownGroup {
                model: Some("gpt-5.4".to_string()),
                reasoning_effort: Some("high".to_string()),
                speed: Some("fast".to_string()),
                estimated_usage_credits_micros: 50_000_000,
                net_new_input_tokens: Some(80),
                cached_input_tokens: Some(20),
                input_tokens: Some(100),
                output_tokens: Some(40),
                total_tokens: Some(140),
            }],
        })),
    ));

    let first_rendered = first_cell.copy_text();
    assert!(first_rendered.contains("50 credits"));
    assert!(first_rendered.contains("GPT-5.4 100%"));
    assert!(!first_rendered.contains("~$"));
    drain_insert_history(&mut rx);
    chat.dispatch_command(SlashCommand::Status);
    let rendered = report(&chat).copy_text();
    assert!(rendered.contains("50 credits"));
    assert!(rendered.contains("GPT-5.4 100%"));
    assert!(rendered.contains("High 100%"));
    assert!(rendered.contains("Fast mode 100%"));
    assert!(rendered.contains("100 input (20 cached) + 40 output"));
    assert!(!rendered.contains("~$"));
    let thread_usage = rendered
        .lines()
        .skip_while(|line| !line.contains("Thread usage:"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_chatwidget_snapshot!(
        "status_command_estimated_thread_usage_without_usd",
        thread_usage
    );
}

#[tokio::test]
async fn status_command_drops_stale_usd_when_updated_usage_has_only_credits() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.plan_type = Some(PlanType::Business);

    chat.dispatch_command(SlashCommand::Status);
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected initial thread usage request, got {event:?}"),
    };
    drain_insert_history(&mut rx);
    assert!(chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 40_000_000,
            estimated_usage_usd_micros: Some(1_820_000),
            groups: Vec::new(),
        })),
    ));

    drain_insert_history(&mut rx);
    chat.dispatch_command(SlashCommand::Status);
    let cached = report(&chat).copy_text();
    assert!(cached.contains("40 credits · ~$1.82"));
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected refreshed thread usage request, got {event:?}"),
    };
    drain_insert_history(&mut rx);
    assert!(chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 50_000_000,
            estimated_usage_usd_micros: None,
            groups: Vec::new(),
        })),
    ));

    drain_insert_history(&mut rx);
    chat.dispatch_command(SlashCommand::Status);
    let refreshed = report(&chat).copy_text();
    assert!(refreshed.contains("50 credits"));
    assert!(!refreshed.contains("~$1.82"));
}

// [ag] The daemon connection may already advertise the replacement version.
#[cfg(any(target_os = "linux", all(target_os = "macos", target_arch = "aarch64")))]
#[tokio::test]
async fn ag_status_shows_the_server_running_this_conversation() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    let owner = crate::backend_id::BackendId::new();
    let id = ThreadId::new();
    chat.thread_id = Some(id);
    chat.app_event_tx = chat.app_event_tx.for_widget(Some(owner));
    chat.remote_connection = Some(crate::status::remote_connection::RemoteConnectionStatus {
        address: "unix:///tmp/codex.sock".to_owned(),
        version: Some("v1.0.0+ag.9".to_owned()),
        is_local_daemon: true,
        is_managed_daemon: true,
    });
    chat.app_event_tx.set_thread_server(
        owner.thread(id),
        codex_app_server_protocol::ThreadServerChangedNotification {
            thread_id: id.to_string(),
            version: "1.0.0+ag.8".to_owned(),
            retiring: true,
            updating: false,
        },
    );
    chat.dispatch_command(SlashCommand::Status);
    let status = report(&chat).copy_text();
    assert!(status.contains("1.0.0+ag.8"));
}

#[tokio::test]
async fn status_command_requests_thread_usage_for_remote_connection_metadata() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.update_account_state(
        /*status_account_display*/ None,
        Some(PlanType::Business),
        /*has_chatgpt_account*/ false,
        /*has_codex_backend_auth*/ true,
    );
    chat.remote_connection = Some(crate::status::remote_connection::RemoteConnectionStatus {
        address: "wss://remote.example.com".to_string(),
        version: Some("v1.0.0".to_string()),
        is_local_daemon: false,
        is_managed_daemon: false,
    });

    chat.dispatch_command(SlashCommand::Status);

    assert_matches!(rx.try_recv(), Ok(AppEvent::RefreshThreadUsage { .. }));
}

#[tokio::test]
async fn status_command_requests_thread_usage_with_backend_only_authentication() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.update_account_state(
        /*status_account_display*/ None,
        Some(PlanType::Business),
        /*has_chatgpt_account*/ false,
        /*has_codex_backend_auth*/ true,
    );
    assert!(!chat.has_chatgpt_account());
    assert!(chat.has_codex_backend_auth());
    chat.dispatch_command(SlashCommand::Status);

    assert_matches!(rx.try_recv(), Ok(AppEvent::RefreshThreadUsage { .. }));
}

#[tokio::test]
async fn account_change_dismisses_status_during_usage_refresh() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.plan_type = Some(PlanType::Business);

    chat.dispatch_command(SlashCommand::Status);
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected thread usage request, got {event:?}"),
    };
    drain_insert_history(&mut rx);

    chat.handle_key_event(KeyCode::Down.into());
    chat.update_account_state(
        /*status_account_display*/ None, /*plan_type*/ None,
        /*has_chatgpt_account*/ false, /*has_codex_backend_auth*/ false,
    );

    assert!(chat.active_status.upgrade().is_none());
    assert!(chat.bottom_pane.no_modal_or_popup_active());
    assert!(!chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 50_000_000,
            estimated_usage_usd_micros: Some(1_820_000),
            groups: Vec::new(),
        })),
    ));
    assert!(drain_insert_history(&mut rx).is_empty());
}

#[tokio::test]
async fn thread_change_dismisses_status_during_usage_refresh() {
    let (mut chat, mut rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let thread_id = ThreadId::new();
    chat.thread_id = Some(thread_id);
    chat.plan_type = Some(PlanType::Business);

    chat.dispatch_command(SlashCommand::Status);
    let request_id = match rx.try_recv() {
        Ok(AppEvent::RefreshThreadUsage { request_id, .. }) => request_id,
        event => panic!("expected thread usage request, got {event:?}"),
    };
    drain_insert_history(&mut rx);

    chat.handle_thread_session_quiet(super::app_server::configured_thread_session(ThreadId::new()));
    assert!(!render_bottom_popup(&chat, /*width*/ 80).contains("Session status"));
    drain_insert_history(&mut rx);

    assert!(!chat.finish_thread_usage_refresh(
        thread_id,
        request_id,
        Ok(ThreadUsageOutcome::Available(ThreadUsage {
            native_usage_usd_micros: None,
            thread_id: thread_id.to_string(),
            estimated_usage_credits_micros: 50_000_000,
            estimated_usage_usd_micros: Some(1_820_000),
            groups: Vec::new(),
        })),
    ));
    assert!(drain_insert_history(&mut rx).is_empty());
}

#[tokio::test]
async fn ag_status_labels_the_side_chat_id_on_the_session_tab() {
    use crate::app_server_session::SideChatStorage;

    let (mut chat, mut events, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    for (storage, label) in [
        (Some(SideChatStorage::Attached), "Side chat ID"),
        (Some(SideChatStorage::Temporary), "Side chat ID"),
        (None, "Session"),
    ] {
        let id = ThreadId::new();
        chat.thread_id = Some(id);
        chat.set_side_storage(storage);
        chat.dispatch_command(SlashCommand::Status);
        let overview = render_bottom_popup(&chat, 80);
        assert!(!overview.contains(&id.to_string()));
        chat.handle_key_event(KeyCode::Right.into());
        chat.handle_key_event(KeyCode::Right.into());
        let session = render_bottom_popup(&chat, 80);
        assert!(session.contains(&format!("{label}:")), "{session}");
        chat.handle_key_event(KeyCode::Up.into());
        chat.handle_key_event(KeyCode::Enter.into());
        assert_matches!(
            events.try_recv(), Ok(AppEvent::CopySelection { label: copied, text, .. })
                if copied == label && text.as_ref() == id.to_string()
        );
        chat.handle_key_event(KeyCode::Esc.into());
    }
}

#[tokio::test]
async fn ag_status_uses_rendered_usage_link_and_scrolls_wrapped_rows() {
    use crossterm::event::MouseButton;
    use crossterm::event::MouseEvent;
    use crossterm::event::MouseEventKind;

    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    set_chatgpt_auth(&mut chat);
    chat.show_status(None);
    let rendered = render_bottom_popup(&chat, 100);
    let footer = rendered
        .lines()
        .find(|line| line.contains("usage settings"))
        .unwrap();
    let area = chat.selectable_view_area().unwrap();
    let mouse = MouseEvent {
        column: crate::width::display_width(footer.split_once("usage settings").unwrap().0) as u16,
        row: area.bottom() - 2,
        kind: MouseEventKind::Down(MouseButton::Left),
        modifiers: KeyModifiers::NONE,
    };
    chat.handle_rendered_mouse(mouse);
    assert_matches!(
        std::iter::from_fn(|| events.try_recv().ok())
            .find(|event| matches!(event, AppEvent::OpenUrlInBrowser { .. })),
        Some(AppEvent::OpenUrlInBrowser { url }) if Some(url.as_str()) == report(&chat).usage_url()
    );
    let short = |chat: &ChatWidget| render_bottom_popup_at_size(chat, 42, 7);
    let first = short(&chat);
    let area = chat.selectable_view_area().unwrap();
    let wheel = MouseEvent {
        column: area.x + 2,
        row: area.y + 3,
        kind: MouseEventKind::ScrollDown,
        ..mouse
    };
    chat.handle_rendered_mouse(wheel);
    assert_ne!(short(&chat), first);
    chat.handle_rendered_mouse(MouseEvent {
        kind: MouseEventKind::ScrollUp,
        ..wheel
    });
    assert_eq!(short(&chat), first);
}

#[tokio::test]
async fn status_modal_selects_and_copies_fields_through_an_active_turn() {
    use crate::clipboard_copy::CopyFormat;
    use crate::clipboard_copy::CopyStatus;

    let (mut chat, mut events, mut ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    let id = "019fc8ab-1fb2-7000-8000-000000000001";
    chat.thread_id = Some(ThreadId::from_string(id).unwrap());
    chat.thread_name = Some("Investigate request status".into());
    chat.config.cwd = test_path_buf("/tmp/project").abs();
    chat.token_info = Some(make_token_info(
        /*total_tokens*/ 172_000, /*context_window*/ 258_000,
    ));
    chat.on_rolling_rate_limit_snapshot(snapshot(/*percent*/ 8.0));
    chat.insert_str("current draft");
    chat.dispatch_command(SlashCommand::Status);
    let render = |chat: &ChatWidget, width| {
        normalize_snapshot_paths(
            render_bottom_popup(chat, width)
                .replace(codex_build_info::runtime_version(), "VERSION"),
        )
    };
    let open = render(&chat, 80);
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(events.try_recv().is_err());
    chat.handle_key_event(KeyCode::Char('j').into());
    let first = render(&chat, 80);
    chat.handle_key_event(KeyCode::Up.into());
    let last = render(&chat, 80);
    chat.handle_key_event(KeyCode::Down.into());
    assert_eq!(render(&chat, 80), first);
    for (key, expected) in [
        (KeyCode::Down, &first),
        (KeyCode::Up, &last),
        (KeyCode::Char('k'), &last),
    ] {
        chat.handle_key_event(KeyCode::Right.into());
        chat.handle_key_event(KeyCode::Left.into());
        assert_eq!(render(&chat, 80), open);
        chat.handle_key_event(key.into());
        assert_eq!(&render(&chat, 80), expected);
    }
    assert_chatwidget_snapshot!(
        "status_modal_overview",
        format!("Open\n{open}\n\nFirst j or ↓\n{first}\n\nFirst k or ↑\n{last}")
    );
    chat.handle_key_event(KeyCode::Char('k').into());
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(
        events.try_recv(), Ok(AppEvent::CopySelection { text, .. })
            if text.as_ref() == "35% left (172K used / 258K)"
    );
    chat.handle_key_event(KeyCode::Right.into());
    assert_chatwidget_snapshot!("status_modal_configuration", render(&chat, 80));
    chat.handle_key_event(KeyCode::Right.into());
    let session = render(&chat, 80);
    assert_chatwidget_snapshot!("status_modal_session", session);
    chat.handle_key_event(KeyCode::Char('u').into());
    assert_matches!(
        events.try_recv(), Ok(AppEvent::OpenUrlInBrowser { url })
            if Some(url.as_str()) == report(&chat).usage_url()
    );
    assert_eq!(render(&chat, 80), session);

    chat.transcript
        .record_agent_markdown("A reply".into(), "A reply".into());
    chat.handle_key_event(KeyCode::Char('j').into());
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(
        events.try_recv(), Ok(AppEvent::CopySelection { label, text, feedback: Some(_), format: CopyFormat::PlainText })
            if label == "Thread name" && text.as_ref() == "Investigate request status"
    );
    chat.handle_key_event(KeyCode::Char('k').into());
    chat.handle_key_event(KeyCode::Enter.into());
    let AppEvent::CopySelection {
        text,
        label,
        format,
        feedback: Some(feedback),
    } = events.try_recv().unwrap()
    else {
        panic!("expected the ID");
    };
    assert_eq!((text.as_ref(), format), (id, CopyFormat::PlainText));
    chat.report_copy_result(&label, &Ok(CopyStatus::Pending(1)), Some(feedback.clone()));
    assert!(render(&chat, 80).contains("Copying Session"));
    chat.finish_clipboard(
        &(1, Ok(CopyStatus::Confirmed)),
        /*composer_visible*/ false,
    );
    assert!(render(&chat, 80).contains("Copied Session"));
    chat.report_copy_result(&label, &Ok(CopyStatus::Unconfirmed), Some(feedback.clone()));
    assert!(render(&chat, 44).contains("Sent Session · try pasting"));
    chat.report_copy_result(&label, &Ok(CopyStatus::Pending(2)), Some(feedback));
    chat.bottom_pane.set_task_running(/*running*/ true);
    let running = render(&chat, 80);
    assert!(
        running.contains("Working") && !running.contains("to interrupt"),
        "{running}"
    );
    chat.handle_key_event(KeyCode::Esc.into());
    assert!(chat.bottom_pane.is_task_running());
    assert!(chat.bottom_pane.no_modal_or_popup_active());
    assert_eq!(chat.composer_text_with_pending(), "current draft");
    chat.dispatch_command(SlashCommand::Status);
    chat.finish_clipboard(
        &(2, Err("late error".into())),
        /*composer_visible*/ false,
    );
    assert!(!render(&chat, 80).contains("late error"));
    assert!(drain_insert_history(&mut events).is_empty());
    assert!(ops.try_recv().is_err());
}

#[tokio::test]
async fn status_modal_fits_the_tallest_tab_and_scrolls_only_in_a_short_pane() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.config.cwd = test_path_buf("/tmp/project").abs();
    chat.thread_name = Some(
        "Investigate why the task queue pauses when a client reconnects and how to resume pending work without starting duplicate jobs".into()
    );
    chat.insert_str("/status");
    chat.handle_key_event(KeyCode::Enter.into());
    let overview = render_bottom_popup(&chat, /*width*/ 32);
    chat.handle_key_event(KeyCode::Left.into());
    let tall = render_bottom_popup(&chat, /*width*/ 32);
    let short =
        |chat: &ChatWidget| render_bottom_popup_at_size(chat, /*width*/ 32, /*height*/ 9);
    chat.handle_key_event(KeyCode::Down.into());
    let top = short(&chat);
    chat.handle_key_event(KeyCode::PageDown.into());
    let middle = short(&chat);
    chat.handle_key_event(KeyCode::Enter.into());
    let event = std::iter::from_fn(|| events.try_recv().ok())
        .find(|event| matches!(event, AppEvent::CopySelection { .. }));
    assert_matches!(event, Some(AppEvent::CopySelection { text, .. }) if Some(text.as_ref()) == chat.thread_name.as_deref());
    chat.handle_key_event(KeyCode::Down.into());
    let bottom = short(&chat);
    chat.handle_key_event(KeyCode::Home.into());
    assert_eq!(short(&chat), top);
    chat.handle_key_event(KeyCode::End.into());
    assert_eq!(short(&chat), bottom);
    assert_chatwidget_snapshot!(
        "status_modal_scrolled_narrow",
        format!("Overview\n{overview}\n\nSession\n{tall}\n\nShort, top\n{top}\n\nPage down\n{middle}\n\nEnd\n{bottom}")
            .replace(codex_build_info::runtime_version(), "VERSION")
    );
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("› Collaboration mode"));
    assert_eq!(short(&chat), bottom);
    chat.handle_key_event(KeyCode::PageUp.into());
    chat.handle_key_event(KeyCode::Enter.into());
    chat.handle_key_event(KeyCode::Esc.into());
    assert!(chat.bottom_pane.no_modal_or_popup_active());
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::FollowTranscript
                | AppEvent::InsertHistoryCell(_)
                | AppEvent::CopySelection { .. }
        ))
    );
}

#[tokio::test]
async fn status_modal_yields_shortcuts_to_custom_tab_keys() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    let mut keymap = crate::keymap::RuntimeKeymap::defaults();
    keymap.list.move_right = vec![
        key_hint::plain(KeyCode::Char('i')),
        key_hint::plain(KeyCode::Char('u')),
    ];
    keymap.list.move_left = vec![key_hint::plain(KeyCode::Char('c'))];
    keymap.list.move_down = vec![key_hint::plain(KeyCode::Char('n'))];
    keymap.list.move_up = vec![key_hint::plain(KeyCode::Char('p'))];
    keymap.list.accept = vec![key_hint::plain(KeyCode::Char('y'))];
    chat.bottom_pane.set_keymap_bindings(&keymap);
    chat.dispatch_command(SlashCommand::Status);

    let overview = render_bottom_popup(&chat, /*width*/ 80);
    assert!(
        overview.contains("c/i tabs · p/n select · a copy all"),
        "{overview}"
    );
    assert!(overview.contains("usage settings") && !overview.contains("u usage"));
    chat.handle_key_event(KeyCode::Char('i').into());
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("Directory:"));
    chat.handle_key_event(KeyCode::Char('c').into());
    assert_eq!(render_bottom_popup(&chat, /*width*/ 80), overview);
    chat.handle_key_event(KeyCode::Char('u').into());
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("Directory:"));
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::CopySelection { .. } | AppEvent::OpenUrlInBrowser { .. }
        ))
    );
    chat.handle_key_event(KeyCode::Char('a').into());
    assert_matches!(events.try_recv(), Ok(AppEvent::CopySelection { text, .. }) if text.as_ref() == report(&chat).copy_text());
    chat.handle_key_event(KeyCode::Char('n').into());
    assert!(render_bottom_popup(&chat, /*width*/ 80).contains("y copy"));
    chat.handle_key_event(KeyCode::Char('y').into());
    assert_matches!(events.try_recv(), Ok(AppEvent::CopySelection { label, .. }) if label == "Model");
}

#[tokio::test]
async fn quota_selection_follows_its_bucket_and_window_when_the_report_changes() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    set_chatgpt_auth(&mut chat);
    let mut extra = snapshot(/*percent*/ 10.0);
    extra.limit_id = Some("extra".into());
    chat.on_rate_limit_snapshot(Some(extra));
    let request = uuid::Uuid::new_v4();
    chat.show_status(Some(request));
    chat.handle_key_event(KeyCode::Up.into());
    // The selected primary window gets a group heading and a sibling. Both buckets
    // now have the same primary label, and the ordinary bucket sorts first.
    let mut extra = snapshot(/*percent*/ 33.0);
    extra.limit_id = Some("extra".into());
    extra.secondary = snapshot(/*percent*/ 24.0).primary;
    chat.finish_status_rate_limit_refresh(request, vec![snapshot(/*percent*/ 15.0), extra]);
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(events.try_recv(), Ok(AppEvent::CopySelection { text, .. }) if text.as_ref() == "67% left");
    chat.handle_key_event(KeyCode::Up.into());
    chat.handle_key_event(KeyCode::Enter.into());
    assert_matches!(events.try_recv(), Ok(AppEvent::CopySelection { text, .. }) if text.as_ref() == "85% left");

    let request = uuid::Uuid::new_v4();
    chat.show_status(Some(request));
    chat.handle_key_event(KeyCode::Up.into());
    let mut single = snapshot(/*percent*/ 33.0);
    single.limit_id = Some("extra".into());
    chat.finish_status_rate_limit_refresh(request, vec![single]);
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(events.try_recv().is_err());
    assert!(!render_bottom_popup(&chat, /*width*/ 80).contains("enter copy"));
}
