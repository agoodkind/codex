// [ag] These tests check which turn events trigger suggestions.
//! Tests follow-up suggestion eligibility and deduplication.

use super::*;
use codex_app_server_protocol::Turn;
use codex_app_server_protocol::TurnStartedNotification;
use pretty_assertions::assert_eq;

fn running_turn() -> Turn {
    Turn {
        id: "turn".into(),
        client_turn_id: None,
        root_turn_id: None,
        items: vec![],
        items_view: Default::default(),
        status: TurnStatus::InProgress,
        error: None,
        started_at: None,
        completed_at: None,
        duration_ms: None,
    }
}

#[tokio::test]
async fn ag_prompt_suggestion_follows_completed_and_failed_live_turns_once() {
    for (enabled, status, replay, expected) in [
        (false, TurnStatus::Completed, None, 0),
        (true, TurnStatus::Failed, None, 1),
        (true, TurnStatus::Interrupted, None, 0),
        (
            true,
            TurnStatus::Completed,
            Some(ReplayKind::ResumeInitialMessages),
            0,
        ),
        (true, TurnStatus::Completed, None, 1),
    ] {
        let (mut chat, _, mut events, _) =
            super::super::tests::helpers::make_chatwidget_manual_with_sender().await;
        let thread_id = ThreadId::new();
        chat.thread_id = Some(thread_id);
        chat.local_settings.tui.suggestions.automatic = Some(enabled);
        let turn = running_turn();
        chat.handle_server_notification(
            ServerNotification::TurnStarted(TurnStartedNotification {
                thread_id: thread_id.to_string(),
                turn: turn.clone(),
            }),
            replay,
        );
        chat.handle_server_notification(
            ServerNotification::ItemCompleted(ItemCompletedNotification::new(
                thread_id.to_string(),
                turn.id.clone(),
                ThreadItemPayload::AgentMessage {
                    file_environment: None,
                    id: "answer".into(),
                    text: "Done".into(),
                    phase: None,
                    moderation: None,
                    delivery: None,
                    questions: None,
                    intelligent_ui: None,
                    memory_citation: None,
                },
                None,
                0,
            )),
            replay,
        );
        let count_title_turn = replay.is_none() && status == TurnStatus::Completed;
        let completed = ServerNotification::TurnCompleted(TurnCompletedNotification {
            thread_id: thread_id.to_string(),
            turn: Turn { status, ..turn },
        });
        chat.handle_server_notification(completed.clone(), replay);
        chat.handle_server_notification(completed, replay);
        let mut requests = 0;
        let mut counted = false;
        while let Ok(event) = events.try_recv() {
            if let AppEvent::TitleTurnCompleted {
                ref turn_id,
                proposed_plan,
                ..
            } = event
            {
                assert!(!proposed_plan);
                assert_eq!(turn_id, "turn");
                counted = true;
            }
            if matches!(event, AppEvent::GeneratePromptSuggestion(_)) {
                requests += 1;
            }
        }
        assert_eq!(counted, count_title_turn);
        assert_eq!(requests, expected);
    }
}

#[tokio::test]
async fn ag_workspace_check_delays_automatic_suggestions() {
    let (mut chat, _, mut events, _) =
        super::super::tests::helpers::make_chatwidget_manual_with_sender().await;
    chat.thread_id = Some(ThreadId::new());
    chat.local_settings.tui.suggestions.automatic = Some(true);
    for pending in [true, false] {
        chat.set_workspace_pending_for_test(pending);
        chat.reconcile_prompt_suggestion(Some("turn".into()), Some(TurnStatus::Completed), None);
        let requested = std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppEvent::GeneratePromptSuggestion(_)));
        assert_eq!(requested, !pending);
    }
}

#[tokio::test]
async fn ag_suggest_uses_guidance_only_for_the_requested_draft() {
    let (mut chat, _, mut events, _) =
        super::super::tests::helpers::make_chatwidget_manual_with_sender().await;
    chat.thread_id = Some(ThreadId::new());
    chat.dispatch_command_with_args(SlashCommand::Suggest, "  add tests  ".into(), vec![]);
    chat.submit_queued_slash_prompt(UserMessage::from("/suggest explain the fix").into());
    chat.dispatch_command_with_args(SlashCommand::Suggest, " \t ".into(), vec![]);
    chat.submit_queued_slash_prompt(UserMessage::from("/suggest").into());

    let requests = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            AppEvent::GeneratePromptSuggestion(request) => Some((request.manual, request.guidance)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        requests,
        vec![
            (true, Some("add tests".to_owned())),
            (true, Some("explain the fix".to_owned())),
            (true, None),
            (true, None),
        ]
    );
}

#[tokio::test]
async fn ag_resumed_turn_suggests_after_a_plan_while_typing() {
    for item_arrived_early in [true, false] {
        let (mut chat, _, mut events, _) =
            super::super::tests::helpers::make_chatwidget_manual_with_sender().await;
        let thread_id = ThreadId::new();
        chat.thread_id = Some(thread_id);
        chat.local_settings.tui.suggestions.automatic = Some(true);
        let mut turn = running_turn();
        chat.replay_thread_turns(vec![turn.clone()], ReplayKind::ResumeInitialMessages);
        chat.insert_str("draft");
        let plan = ThreadItemPayload::Plan {
            id: "plan".into(),
            text: "Check the configuration.".into(),
        };
        if item_arrived_early {
            chat.handle_server_notification(
                ServerNotification::ItemCompleted(ItemCompletedNotification::new(
                    thread_id.to_string(),
                    turn.id.clone(),
                    plan,
                    None,
                    0,
                )),
                None,
            );
        } else {
            turn.items
                .push(codex_app_server_protocol::ThreadItem::untimed(plan));
        }
        turn.status = TurnStatus::Completed;
        chat.handle_server_notification(
            ServerNotification::TurnCompleted(TurnCompletedNotification {
                thread_id: thread_id.to_string(),
                turn,
            }),
            None,
        );
        let mut title_checks = Vec::new();
        let mut requests = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let AppEvent::TitleTurnCompleted {
                ref turn_id,
                proposed_plan: true,
                ..
            } = event
            {
                title_checks.push(turn_id.clone());
            }
            if let AppEvent::GeneratePromptSuggestion(request) = event {
                requests.push(request.turn_id);
            }
        }
        assert_eq!(title_checks, vec!["turn"]);
        assert_eq!(requests, vec![Some("turn".to_owned())]);
        assert_eq!(chat.composer_draft_snapshot().text, "draft");
    }
}
