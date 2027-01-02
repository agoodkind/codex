//! [ag] The daemon reports update interruptions through both notifications and history.

use super::*;
use codex_app_server_protocol::ServerNotification;
use codex_app_server_protocol::TurnCompletedNotification;
use codex_app_server_transport::daemon_recovery::upgrade_interruption_message;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::UnboundedReceiver;

fn rows(events: &mut UnboundedReceiver<AppEvent>) -> Vec<String> {
    let mut rows = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let AppEvent::InsertHistoryCell(cell) = event {
            rows.extend(cell.display_lines(100).iter().map(ToString::to_string));
        }
    }
    rows
}

fn interrupted(id: &str, elapsed_ms: u64) -> Turn {
    let mut stopped = turn(id, TurnStatus::Interrupted, &[]);
    stopped.error = Some(
        serde_json::from_value(serde_json::json!({
            "message": upgrade_interruption_message(elapsed_ms)
        }))
        .expect("valid update interruption"),
    );
    stopped
}

#[tokio::test]
async fn ag_daemon_reconnect_keeps_the_open_chat_until_replay() -> color_eyre::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;
    let (mut app, mut events, _) = make_test_app_with_channels().await;
    let thread = ThreadId::new();
    let session = test_thread_session(thread, app.config.cwd.to_path_buf());
    app.configure_test_session_quiet(session.clone());
    let mut server =
        crate::start_embedded_app_server_for_picker(app.chat_widget.config_ref()).await?;
    app.app_server_target = crate::AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    app.reconnect.offline = true;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    app.chat_widget.apply_external_edit("Visible draft".into());
    let size = tui.prepare_draw_size()?;
    app.render_chat_widget_frame(&mut tui, size)?;
    let visible = tui.terminal.previous_buffer().clone();
    let channel = crate::app::ThreadEventChannel::new_with_session(
        crate::app::THREAD_EVENT_CHANNEL_CAPACITY,
        session,
        vec![interrupted("current", 4_000)],
    );
    let snapshot = channel.store.lock().await.snapshot();
    app.threads.thread_event_channels.insert(thread, channel);
    app.render_thread_snapshot(&mut tui, &mut server, thread, snapshot, false)
        .await?;
    assert_eq!(tui.terminal.previous_buffer(), &visible);
    while let Ok(event) = events.try_recv() {
        if matches!(
            event,
            AppEvent::ResetTranscriptForThreadSwitchPreservingScreen
        ) {
            return Ok(());
        }
    }
    panic!("The reconnect did not preserve the open chat.");
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
#[tokio::test]
async fn ag_restart_defers_only_the_reconnecting_turn_until_completion() {
    use crate::history_cell::HistoryCell;
    use crate::history_cell::InterruptionNotice;
    let id = ThreadId::new();
    let notice = InterruptionNotice::update(&interrupted("current", 4_000)).unwrap();
    let prior = InterruptionNotice::update(&interrupted("previous", 1_000)).unwrap();
    crate::fork_update::remember_reconnecting_turns(&[(id, "current".to_owned())].into());
    crate::fork_update::defer_completion(true);
    assert!(notice.display_lines(90).is_empty());
    let (app, _, _) = crate::app::tests::make_test_app_with_channels().await;
    let frames = app.chat_widget.frame_requester();
    crate::fork_update::show_daemon_completion(notice, &frames);
    assert!(crate::fork_update::activity(&frames).is_none());
    assert_eq!(
        prior.display_lines(90)[0].to_string(),
        "✓ Codex updated (took 1 second)."
    );
    crate::fork_update::defer_completion(false);
    assert_eq!(
        crate::fork_update::activity(&frames).unwrap().to_string(),
        "Codex daemon updated (took 4 seconds)."
    );
    assert_eq!(
        InterruptionNotice::updated().display_lines(90)[0].to_string(),
        format!(
            "✓ Codex updated to version {}.",
            codex_build_info::runtime_version()
        )
    );
}

fn recorded_turn(id: &str, start: Option<u64>, end: u64) -> Turn {
    let mut turn = turn(id, TurnStatus::Interrupted, &[]);
    turn.error = Some(
        codex_protocol::protocol::ErrorEvent {
            message: codex_app_server_protocol::update_interruption::recorded_message(
                "0.180.0+ag.86",
                start,
                end,
            ),
            codex_error_info: None,
            misalignment: None,
        }
        .into(),
    );
    turn
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
#[tokio::test(start_paused = true)]
async fn ag_combined_update_waits_for_focus_after_the_resumed_turn() {
    use crate::chatwidget::tests::render_bottom_popup;
    use crate::fork_update;
    use std::time::Duration;

    for (start, end, duration, away) in [(4000, 6000, 5, true), (8000, 10000, 6, false)] {
        let (mut app, _, _) = crate::app::tests::make_test_app_with_channels().await;
        let id = ThreadId::new();
        app.configure_test_session_quiet(crate::app::tests::test_thread_session(
            id,
            app.config.cwd.to_path_buf(),
        ));
        let mut previous = recorded_turn("source", Some(1000), 5000);
        previous.root_turn_id = Some("source".into());
        let mut active = turn("continuation", TurnStatus::InProgress, &[]);
        active.client_turn_id = Some("daemon_recovery:source".into());
        active.root_turn_id = previous.root_turn_id.clone();
        fork_update::begin_restart(id, Some(previous.id.clone()), Some(start));
        let chat = &mut app.chat_widget;
        let app_frames = chat.frame_requester();
        let finish = || {
            if let Some(notice) = fork_update::finish_restart(Some(id), || end) {
                fork_update::show_completion(notice, &app_frames);
            }
        };
        if away {
            finish();
        }
        chat.replay_thread_turns(vec![previous, active.clone()], ReplayKind::ThreadSnapshot);
        if !away {
            finish();
        }
        let expected = format!(
            "✓ Codex updated to version {} (took {duration} seconds)",
            codex_build_info::runtime_version()
        );
        let check = |widget: &crate::chatwidget::ChatWidget, focused| {
            let frame = render_bottom_popup(widget, 130);
            assert!(frame.contains(&expected), "{frame}");
            assert_eq!(frame.matches("updated to version").count(), 1);
            let row = frame.lines().find(|line| line.contains(&expected)).unwrap();
            assert!(row.ends_with(&expected), "{row}");
            assert!(!frame.contains("Work resumed automatically"));
            if widget.is_agent_turn_running() {
                assert!(row.contains("Working") && row.contains(") · ✓"), "{row}");
            } else {
                assert_eq!(row.trim(), expected);
            }
            widget.update_frame(focused);
        };
        check(chat, true);
        tokio::time::advance(Duration::from_secs(120)).await;
        check(chat, !away);
        active.status = TurnStatus::Completed;
        if away {
            active.items_view = codex_app_server_protocol::TurnItemsView::NotLoaded;
            chat.replay_thread_turns(vec![active], ReplayKind::ThreadSnapshot);
            check(chat, false);
            let (other, _, _) = crate::app::tests::make_test_app_with_channels().await;
            assert!(!render_bottom_popup(&other.chat_widget, 130).contains(&expected));
            other.chat_widget.update_frame(true);
            tokio::time::advance(Duration::from_secs(5 * 3600)).await;
        } else {
            chat.handle_server_notification(
                ServerNotification::TurnCompleted(TurnCompletedNotification {
                    thread_id: id.to_string(),
                    turn: active,
                }),
                None,
            );
        }
        check(chat, true);
        tokio::time::advance(Duration::from_secs(59)).await;
        check(chat, false);
        tokio::time::advance(Duration::from_secs(1)).await;
        let expired = render_bottom_popup(chat, 130);
        assert!(
            !expired.contains("updated to version"),
            "away={away}: {expired}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn ag_recovery_notice_tracks_the_running_continuation() {
    use crate::chatwidget::tests::render_bottom_popup;
    let (mut app, _events, _) = crate::app::tests::make_test_app_with_channels().await;
    let thread = ThreadId::new();
    app.bind_thread_view(Some(thread));
    let mut previous = recorded_turn("source", Some(1000), 5000);
    previous.root_turn_id = Some("source".into());
    previous.items_view = codex_app_server_protocol::TurnItemsView::NotLoaded;
    let mut active = turn("continuation", TurnStatus::InProgress, &[]);
    active.client_turn_id = Some("daemon_recovery:source".into());
    active.root_turn_id = previous.root_turn_id.clone();
    let owner = crate::backend_id::BackendId::new();
    app.bind_test_backend(owner);
    app.app_server_target = crate::AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    let session = crate::app::tests::test_thread_session(thread, app.config.cwd.to_path_buf());
    let turns = vec![previous.clone(), active.clone()];
    let channel = crate::app::ThreadEventChannel::new_with_session(
        crate::app::THREAD_EVENT_CHANNEL_CAPACITY,
        session,
        turns.clone(),
    );
    app.threads.thread_event_channels.insert(thread, channel);
    app.chat_widget
        .replay_thread_turns(turns, ReplayKind::ThreadSnapshot);
    let (client, mut commands, _events) = codex_app_server_client::CloudClient::channel(2);
    let server = crate::app_server_session::AppServerSession::new(
        owner,
        codex_app_server_client::AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Embedded,
    );
    let idle = ServerNotification::ThreadStatusChanged(
        codex_app_server_protocol::ThreadStatusChangedNotification {
            thread_id: thread.to_string(),
            status: codex_app_server_protocol::ThreadStatus::Idle,
        },
    );
    let event = codex_app_server_client::AppServerEvent::ServerNotification(Box::new(idle));
    let response = crate::app::agents_overview::tests::overview_thread(
        thread,
        None,
        "Recovered",
        codex_app_server_protocol::ThreadStatus::Active {
            active_flags: vec![],
        },
    );
    {
        let handling = app.handle_app_server_event(&server, event);
        tokio::pin!(handling);
        let request = tokio::select! {
            _ = &mut handling => panic!("The terminal accepted idle without checking the daemon"),
            request = commands.recv() => request.unwrap(),
        };
        request
            .response
            .send(Ok(Ok(serde_json::json!({"thread": response}))))
            .unwrap();
        handling.await;
    }
    assert_eq!(
        app.active_turn_id_for_thread(thread).await.as_deref(),
        Some("continuation")
    );
    let chat = &mut app.chat_widget;
    let completion = |turn| {
        ServerNotification::TurnCompleted(TurnCompletedNotification {
            thread_id: thread.to_string(),
            turn,
        })
    };
    chat.handle_server_notification(completion(previous), None);
    tokio::time::advance(std::time::Duration::from_secs(130)).await;
    let screen = render_bottom_popup(chat, 120);
    assert!(screen.contains("Working"), "{screen}");
    assert!(screen.contains(") · Codex daemon updated to version 0.180.0+ag.86 (took 4 seconds)"), "{screen}");
    active.status = TurnStatus::Completed;
    chat.handle_server_notification(completion(active), None);
    let screen = render_bottom_popup(chat, 120);
    assert!(!screen.contains("Codex daemon updated"), "{screen}");
    assert!(!chat.is_agent_turn_running());
}

#[test]
fn ag_update_interruption_replays_the_recorded_version() {
    use crate::history_cell::HistoryCell;
    use crate::history_cell::InterruptionNotice;
    let turn = recorded_turn("saved", Some(1000), 5000);
    let error = turn.error.as_ref().unwrap();
    assert_eq!(error.message, upgrade_interruption_message(4000));
    let notice = InterruptionNotice::update(&turn).unwrap();
    assert_eq!(
        notice.display_lines(90)[0].to_string(),
        "✓ Codex updated to version 0.180.0+ag.86 (took 4 seconds)."
    );
    for start in [None, Some(5001)] {
        let notice = InterruptionNotice::update(&recorded_turn("saved", start, 5000)).unwrap();
        assert_eq!(
            notice.display_lines(90)[0].to_string(),
            "✓ Codex updated to version 0.180.0+ag.86."
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
#[tokio::test]
async fn ag_update_interruption_counts_only_time_spent_waiting() {
    use crate::fork_update;
    use crate::history_cell::HistoryCell;
    let (mut app, mut events, _) = crate::app::tests::make_test_app_with_channels().await;
    let thread = ThreadId::new();
    let session = crate::app::tests::test_thread_session(thread, app.config.cwd.to_path_buf());
    app.configure_test_session_quiet(session);
    let version = codex_build_info::runtime_version();
    for (start, end, label) in [
        (4000, 6000, "5 seconds"),
        (2000, 4000, "4 seconds"),
        (1000, 5000, "4 seconds"),
        (0, 6000, "6 seconds"),
        (20000, 22000, "6 seconds"),
        (0, 2000, "5 seconds"),
    ] {
        let id = format!("{start}-{end}");
        fork_update::begin_restart(thread, Some(id.clone()), Some(start));
        let turn = recorded_turn(&id, Some(1000), 5000);
        app.chat_widget
            .replay_thread_turns(vec![turn], ReplayKind::ThreadSnapshot);
        assert!(rows(&mut events).is_empty());
        let notice = fork_update::finish_restart(Some(thread), || end).unwrap();
        assert_eq!(
            notice.display_lines(90)[0].to_string(),
            format!("✓ Codex updated to version {version} (took {label}).")
        );
        assert!(fork_update::finish_restart(Some(thread), || end).is_none());
    }
    fork_update::begin_restart(thread, None, Some(15000));
    let notice = fork_update::finish_restart(Some(thread), || 15430).unwrap();
    assert_eq!(
        notice.display_lines(90)[0].to_string(),
        format!("✓ Codex updated to version {version} (took less than a second).")
    );
}

#[tokio::test]
async fn ag_update_interruption_shows_elapsed_time_once_across_live_and_replay() {
    let (mut app, mut events, _) = crate::app::tests::make_test_app_with_channels().await;
    let thread_id = ThreadId::new();
    app.bind_thread_view(Some(thread_id));
    for (elapsed_ms, label) in [
        (430, "less than a second"),
        (1_000, "1 second"),
        (4_000, "4 seconds"),
        (60_000, "1 minute"),
        (83_000, "1 minute 23 seconds"),
        (121_000, "2 minutes 1 second"),
    ] {
        let turn = interrupted(&elapsed_ms.to_string(), elapsed_ms);
        app.chat_widget.handle_server_notification(
            ServerNotification::TurnCompleted(TurnCompletedNotification {
                thread_id: thread_id.to_string(),
                turn: turn.clone(),
            }),
            /*replay_kind*/ None,
        );
        assert!(rows(&mut events).is_empty());
        let line = crate::fork_update::activity(&app.chat_widget.frame_requester()).unwrap();
        assert_eq!(
            line.to_string(),
            format!("Codex daemon updated (took {label}).")
        );
        assert_ne!(line.style.fg, Some(ratatui::style::Color::Green));
        app.chat_widget
            .replay_thread_turns(vec![turn], ReplayKind::ThreadSnapshot);
        assert!(rows(&mut events).is_empty());
    }
}

#[tokio::test]
async fn ag_history_reload_and_overlapping_pages_do_not_repeat_update_notices() {
    let (mut app, mut events, _) = crate::app::tests::make_test_app_with_channels().await;
    let thread_id = ThreadId::new();
    app.bind_thread_view(Some(thread_id));
    let recent = interrupted("recent", 4_000);
    app.chat_widget
        .replay_thread_turns(vec![recent.clone()], ReplayKind::ResumeInitialMessages);
    assert!(rows(&mut events).is_empty());
    let cwd = app.config.cwd.clone();
    let (older, _) = app.project_older_history_cells(
        Vec::new(),
        &[interrupted("earlier", 83_000), recent],
        &HashSet::new(),
        thread_id,
        &cwd,
        RawReasoningVisibility::Hidden,
        /*relocate_split_images*/ false,
        /*preloaded*/ true,
    );
    assert!(older.is_empty());
    assert!(crate::fork_update::activity(&app.chat_widget.frame_requester()).is_none());
}
