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
async fn ag_prompt_suggestion_only_follows_enabled_successful_live_turns() {
    for (enabled, status, replay, expected) in [
        (false, TurnStatus::Completed, None, 0),
        (true, TurnStatus::Failed, None, 0),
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
        chat.local_settings.tui.prompt_suggestions = Some(enabled);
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
                    id: "answer".into(),
                    text: "Done".into(),
                    phase: None,
                    moderation: None,
                    delivery: None,
                    questions: None,
                    memory_citation: None,
                },
                None,
                0,
            )),
            replay,
        );
        let completed = ServerNotification::TurnCompleted(TurnCompletedNotification {
            thread_id: thread_id.to_string(),
            turn: Turn { status, ..turn },
        });
        chat.handle_server_notification(completed.clone(), replay);
        chat.handle_server_notification(completed, replay);
        let mut requests = 0;
        while let Ok(event) = events.try_recv() {
            if matches!(event, AppEvent::GeneratePromptSuggestion(_)) {
                requests += 1;
            }
        }
        assert_eq!(requests, expected);
    }
}

#[tokio::test]
async fn ag_resumed_turn_suggests_after_a_plan_while_typing() {
    for item_arrived_early in [true, false] {
        let (mut chat, _, mut events, _) =
            super::super::tests::helpers::make_chatwidget_manual_with_sender().await;
        let thread_id = ThreadId::new();
        chat.thread_id = Some(thread_id);
        chat.local_settings.tui.prompt_suggestions = Some(true);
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
        let mut requests = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let AppEvent::GeneratePromptSuggestion(request) = event {
                requests.push(request.turn_id);
            }
        }
        assert_eq!(requests, vec![Some("turn".to_owned())]);
        assert_eq!(chat.composer_draft_snapshot().text, "draft");
    }
}
