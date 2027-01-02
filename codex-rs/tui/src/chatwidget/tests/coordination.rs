use super::*;
use codex_config::config_toml::delegation::Pair;
use codex_config::config_toml::delegation::Target;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::Action;
use codex_settings::subagent::panel::Tools;

#[path = "team_model_picker.rs"]
mod team_model_picker; // [ag] Team edits must leave the active chat unchanged.

#[tokio::test]
async fn ag_coordination_remembers_the_choice_for_only_this_chat() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.remember_coordination(CoordinationLevel::Review.suggested().mode());
    chat.restore_coordination();
    assert_eq!(
        chat.coordination_choice(),
        CoordinationLevel::Review.suggested().mode()
    );
    chat.remember_coordination(ModeKind::Default);
    chat.local_settings.delegation.access = CoordinationLevel::Help.suggested();
    chat.restore_coordination();
    assert_eq!(
        chat.coordination_choice(),
        CoordinationLevel::Help.suggested().mode()
    );
    chat.local_settings.delegation.access = Default::default();
    chat.thread_id = Some(ThreadId::new());
    chat.restore_coordination();
    assert_eq!(
        chat.coordination_choice(),
        CoordinationLevel::Delegate.suggested().mode()
    );
}

#[tokio::test]
async fn ag_delegation_model_command_opens_panel_without_changing_access() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    let mode = ModeKind::DelegationWeb;
    let mask = crate::collaboration_modes::mask_for_kind(&chat.model_catalog, mode).unwrap();
    chat.set_collaboration_mask(mask);
    chat.dispatch_command(SlashCommand::Model);
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event, AppEvent::ForkSetting(codex_settings::Event::Delegation(action))
            if matches!(*action, Action::Panel)
        ))
    );
    assert_eq!(chat.active_mode_kind(), mode);
}

#[tokio::test]
async fn ag_shift_tab_skips_delegation_without_a_team_and_preserves_the_draft() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.insert_str("Keep this draft");
    chat.handle_key_event(KeyCode::BackTab.into());
    assert_eq!(chat.active_mode_kind(), ModeKind::Plan);
    chat.handle_key_event(KeyCode::BackTab.into());
    assert!(chat.no_modal_or_popup_active());
    assert_eq!(chat.active_mode_kind(), ModeKind::Default);
    assert_eq!(chat.composer_draft_snapshot().text, "Keep this draft");
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::ForkSetting(codex_settings::Event::Delegation(_))
        ))
    );
}

#[tokio::test]
async fn ag_shift_tab_cycles_through_delegation_when_a_team_is_available() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.local_settings.delegation.pairs.push(Pair {
        coordinator: Target {
            provider: "openai".into(),
            model: "gpt-5.2".into(),
        },
        subagent: Target {
            provider: "openai".into(),
            model: "gpt-5.3-codex".into(),
        },
    });
    let delegation = chat.coordination_choice();
    chat.handle_key_event(KeyCode::BackTab.into());
    assert_eq!(chat.active_mode_kind(), ModeKind::Plan);

    for mode in [delegation, ModeKind::Default] {
        chat.handle_key_event(KeyCode::BackTab.into());
        let requested =
            std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
                AppEvent::ForkSetting(codex_settings::Event::Delegation(action)) => match *action {
                    Action::Switch(mode) => Some(mode),
                    _ => None,
                },
                _ => None,
            });
        assert_eq!(requested, Some(mode));
        assert!(chat.no_modal_or_popup_active());
        let accepted = collaboration_modes::mask_for_kind(&chat.model_catalog, mode).unwrap();
        chat.set_collaboration_mask(accepted);
    }
    assert_eq!(chat.active_mode_kind(), ModeKind::Default);
}

#[tokio::test]
async fn ag_resumed_chat_keeps_the_draft_until_a_missing_team_is_replaced() {
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
    let mut session = super::app_server::configured_thread_session(ThreadId::new());
    let mut mode = chat.current_collaboration_mode().clone();
    mode.mode = CoordinationLevel::Delegate
        .suggested()
        .mode()
        .with_pair(Some([7; 16]));
    session.collaboration_mode = Some(Box::new(mode));
    chat.handle_thread_session(session);
    chat.insert_str("resume");
    chat.handle_key_event(KeyCode::Enter.into());
    assert_eq!(chat.composer_draft_snapshot().text, "resume");
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event, AppEvent::ForkSetting(codex_settings::Event::Delegation(action))
            if matches!(*action, Action::List(Some(mode)) if mode.pair_key() == Some([7; 16]))
        ))
    );
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_delegation_access_preserves_the_coordinator() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(Some("main")).await;
    let mut pair = chat.effective_collaboration_mode();
    pair.mode = ModeKind::Delegation;
    pair.settings.model = "lead".into();
    pair.settings.reasoning_effort = Some(ReasoningEffortConfig::High);
    chat.set_effective_collaboration_mode(pair);
    let mask =
        crate::collaboration_modes::mask_for_kind(&chat.model_catalog, ModeKind::DelegationFiles)
            .unwrap();
    chat.set_collaboration_mask_from_user_action(mask);
    assert_eq!(chat.active_mode_kind(), ModeKind::DelegationFiles);
    assert_eq!(chat.current_model(), "lead");
    assert_eq!(
        chat.effective_reasoning_effort(),
        Some(ReasoningEffortConfig::High)
    );
}

#[tokio::test]
async fn ag_delegation_checkboxes_toggle_each_tool_independently() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.show_access(Tools::Chat, CoordinationLevel::Delegate.suggested(), None);
    for _ in 0..2 {
        chat.handle_key_event(KeyCode::Enter.into());
    }
    for _ in 0..2 {
        chat.handle_key_event(KeyCode::Down.into());
        chat.handle_key_event(KeyCode::Enter.into());
    }
    assert!(!chat.no_modal_or_popup_active());
    let changes = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            AppEvent::ForkSetting(codex_settings::Event::Delegation(action)) => match *action {
                Action::ToolsToggle(index, enabled) => Some((index, enabled)),
                _ => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(changes, [(0, true), (0, false), (1, true), (2, true)]);
}

#[tokio::test]
async fn ag_delegation_permissions_remain_readable_in_a_narrow_picker() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.show_access(Tools::Chat, CoordinationLevel::Delegate.suggested(), None);
    let popup = render_bottom_popup(&chat, 64);
    let rendered = popup.split_whitespace().collect::<Vec<_>>().join(" ");

    for phrase in [
        "Each subagent keeps its own permissions.",
        "Inspect Files Read files and search the workspace.",
        "Search the Web Look up information online.",
        "Run Commands and Edit Files Execute commands and modify files.",
        "Workspace restrictions and approval settings still apply.",
        "These choices apply when this chat enters Delegation.",
    ] {
        assert_eq!(rendered.matches(phrase).count(), 1, "{popup}");
    }
}

#[tokio::test]
async fn ag_preferred_startup_mode_only_affects_fresh_chats() {
    use codex_config::config_toml::delegation::StartupMode;
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.local_settings.tui.startup_mode = StartupMode::Plan;
    chat.handle_thread_session(super::app_server::configured_thread_session(ThreadId::new()));
    assert_eq!(chat.active_mode_kind(), ModeKind::Plan);
    let mut resumed = super::app_server::configured_thread_session(ThreadId::new());
    resumed.collaboration_mode = Some(Box::new(chat.current_collaboration_mode().clone()));
    chat.handle_thread_session(resumed);
    assert_eq!(chat.active_mode_kind(), ModeKind::Default);
    chat.handle_key_event(KeyCode::BackTab.into());
    assert_eq!(chat.active_mode_kind(), ModeKind::Plan);
}

#[tokio::test]
async fn ag_plan_tool_changes_wait_for_implementation() {
    use KeyCode::Char;
    use KeyCode::Down;
    use KeyCode::End;
    use KeyCode::Enter;
    use KeyCode::Esc;
    use KeyCode::Right;
    for last in [vec![Esc], vec![End, Right, Enter], vec![End, Enter]] {
        let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
        let id = ThreadId::new();
        chat.thread_id = Some(id);
        chat.local_settings.delegation.pairs.push(Pair {
            coordinator: Target {
                provider: "openai".into(),
                model: "lead".into(),
            },
            subagent: Target {
                provider: "gemini".into(),
                model: "worker".into(),
            },
        });
        let team = chat.local_settings.delegation.normalized().teams.remove(0);
        let plan = codex_settings::subagent::plan::Plan::new(
            id,
            Some(team.clone()),
            None,
            &Default::default(),
        );
        chat.show_selection_view(crate::bottom_pane::plan_view(plan, 0));
        for key in [Down, Down, Enter, Down, Down, Down, Down, Char(' ')] {
            chat.handle_key_event(key.into());
        }
        let popup = render_bottom_popup(&chat, 110);
        assert!(popup.contains("[x] Search the Web"), "{popup}");
        let launch = last == [End, Enter];
        for key in last {
            chat.handle_key_event(key.into());
        }
        let actions = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|e| match e {
                AppEvent::ForkSetting(codex_settings::Event::Delegation(action)) => Some(*action),
                _ => None,
            })
            .collect::<Vec<_>>();
        if launch {
            assert!(
                matches!(actions.as_slice(), [Action::LaunchPlan(thread,selected,access)]
                if *thread == id && *selected == team && access.inspect && access.web && !access.commands && access.level == CoordinationLevel::Review)
            );
        } else {
            assert!(matches!(actions.as_slice(), [Action::ReopenPlan(thread)] if *thread == id));
        }
        assert_no_submit_op(&mut ops);
    }
}

#[tokio::test]
async fn ag_plan_picker_requests_delegation_before_submission() {
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
    chat.open_plan_implementation_prompt();
    chat.handle_key_event(KeyCode::Down.into());
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,AppEvent::ForkSetting(codex_settings::Event::Delegation(action))
            if matches!(*action,codex_settings::subagent::Action::ImplementPlan)
        ))
    );
    assert_no_submit_op(&mut ops);
}
