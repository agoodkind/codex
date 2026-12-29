use super::*;
use codex_app_server_protocol::ItemCompletedNotification;
use codex_app_server_protocol::PlanDeltaNotification;
use codex_app_server_protocol::ReasoningSummaryTextDeltaNotification;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_inline_reasoning_precedes_overlapping_messages_and_plans() -> Result<()> {
    for (owned, plan, interrupted) in [
        (true, false, false),
        (true, true, false),
        (true, true, true),
        (false, false, false),
    ] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        let mut tui = crate::tui::test_support::make_test_tui()?;
        tui.set_owned_screen(owned)?;
        app.chat_widget.local_settings.transcript_mode =
            crate::transcript_mode::TranscriptMode::resolve(owned, true);
        if plan {
            app.chat_widget
                .set_feature_enabled(Feature::CollaborationModes, true);
            app.chat_widget
                .set_collaboration_mask(CollaborationModeMask {
                    name: "Plan".into(),
                    mode: Some(ModeKind::Plan),
                    model: None,
                    reasoning_effort: None,
                    developer_instructions: None,
                });
        }
        let thread = ThreadId::new();
        let reasoning = |summary| ThreadItemPayload::Reasoning {
            id: "thought".into(),
            summary,
            content: Vec::new(),
        };
        let delta = |text: &str| {
            ServerNotification::ReasoningSummaryTextDelta(ReasoningSummaryTextDeltaNotification {
                thread_id: thread.to_string(),
                turn_id: "turn".into(),
                item_id: "thought".into(),
                delta: text.into(),
                summary_index: 0,
            })
        };
        let later = "Checking sources.\n\n";
        let output = if plan {
            ServerNotification::PlanDelta(PlanDeltaNotification {
                thread_id: thread.to_string(),
                turn_id: "turn".into(),
                item_id: "plan".into(),
                delta: later.into(),
            })
        } else {
            agent_message_delta_notification(thread, "turn", "reply", later)
        };
        for notification in [
            turn_started_notification(thread, "turn"),
            ServerNotification::ItemStarted(ItemStartedNotification::new(
                thread.to_string(),
                "turn".into(),
                reasoning(Vec::new()),
                1000,
            )),
            delta("Earlier"),
            output,
            delta(" summary."),
        ] {
            app.chat_widget
                .handle_server_notification(notification, None);
            app.chat_widget.on_commit_tick();
        }
        let mut drain = |app: &mut App| {
            while let Ok(event) = events.try_recv() {
                app.thread_views
                    .current_mut()
                    .apply_background_event(&tui, event);
            }
        };
        drain(&mut app);
        let rendered = |app: &App| {
            app.transcript_cells
                .iter()
                .flat_map(|cell| cell.display_lines(80))
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let live = rendered(&app);
        assert!(live.contains("Thinking"), "{live}");
        assert!(live.contains("Earlier summary."), "{live}");
        assert!(live.contains("Checking sources."), "{live}");
        assert!(live.find("Earlier") < live.find("Checking"), "{live}");

        if !interrupted {
            app.chat_widget.handle_server_notification(
                ServerNotification::ItemCompleted(ItemCompletedNotification::new(
                    thread.to_string(),
                    "turn".into(),
                    reasoning(vec!["Earlier summary. Final.".into()]),
                    Some(1000),
                    13000,
                )),
                None,
            );
        }
        let status = if interrupted {
            TurnStatus::Interrupted
        } else {
            TurnStatus::Completed
        };
        app.chat_widget
            .handle_server_notification(turn_completed_notification(thread, "turn", status), None);
        app.chat_widget
            .handle_server_notification(delta("Stale"), None);
        drain(&mut app);
        let done = rendered(&app);
        assert_eq!(done.matches("Earlier").count(), 1, "{done}");
        assert_eq!(done.matches("Checking sources.").count(), 1, "{done}");
        assert!(done.find("Earlier") < done.find("Checking"), "{done}");
        assert!(!done.contains("Stale"), "{done}");
        if !interrupted {
            assert!(done.contains("Thought for 12s"), "{done}");
            assert!(done.contains("Final."), "{done}");
        }
        if !owned {
            app.flush_native_history(&mut tui);
            let printed = tui
                .pending_history_lines_for_test()
                .iter()
                .map(rendered_line_text)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(printed.contains("Earlier summary. Final."), "{printed}");
            assert!(printed.contains("Checking sources."), "{printed}");
            assert!(
                printed.find("Earlier") < printed.find("Checking"),
                "{printed}"
            );
        }
    }
    Ok(())
}
