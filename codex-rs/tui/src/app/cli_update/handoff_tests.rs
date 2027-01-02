//! [ag] Exercise the macOS CLI restart while the daemon transfers an idle chat.

use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_cli_restart_paints_both_editors_before_the_first_focus_change() -> color_eyre::Result<()>
{
    use crate::app::tests::make_test_app_with_channels;
    use crate::app_server_session::SideChatStorage;

    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    crate::app::test_support::enable_side_retention(&mut app)?;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    let mut server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let primary = server.start_thread(&app.config).await?;
    let parent = primary.session.thread_id;
    let other = server.start_thread(&app.config).await?;
    let child = other.session.thread_id;
    server.thread_set_name(child, "Side".into()).await?;
    app.enqueue_primary_thread_session(primary.session.clone(), vec![])
        .await?;
    let mut side = crate::app::side::SideThreadState::new(parent);
    side.storage = SideChatStorage::Attached;
    app.threads.side_threads.insert(child, side);
    app.sidebar_mut().show(
        crate::app::sidebar::SidebarContent::Chat(child),
        crate::app::sidebar::PaneFocus::Main,
    );
    app.chat_widget.apply_external_edit("side stash".into());
    let stash = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    app.chat_widget.handle_key_event(stash);
    app.chat_widget.apply_external_edit("side draft".into());
    let saved = app.chat_widget.capture_thread_input_state();
    let channel = app.ensure_thread_channel(child);
    {
        let mut store = channel.store.lock().await;
        store.set_session(other.session, vec![]);
        store.input_state = saved;
    }
    app.chat_widget.apply_external_edit(String::new());
    app.chat_widget.handle_key_event(stash);
    app.chat_widget.apply_external_edit("main stash".into());
    app.chat_widget.handle_key_event(stash);
    app.chat_widget.apply_external_edit("main draft".into());
    let restart = snapshot(
        &mut app,
        "candidate".into(),
        RestartKind::Update,
        false,
        true,
        None,
        &HashMap::new(),
    )
    .unwrap()
    .expect("restart");
    let envelope = serde_json::to_value(restart)?;
    let saved: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    app.config.codex_home = saved.home.clone().try_into()?;
    app.bind_test_backend(server.backend_id());
    crate::app::test_support::enable_side_retention(&mut app)?;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    app.enqueue_primary_thread_session(primary.session, vec![])
        .await?;
    Box::pin(restore_session(&mut app, &mut tui, &mut server, saved)).await?;
    let areas = [
        ratatui::layout::Rect::new(0, 0, 90, 30),
        ratatui::layout::Rect::new(91, 0, 89, 30),
    ];
    assert!(crate::app::side_pane::pair_layout(&app, child, areas).is_some());
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    assert_eq!(app.chat_widget.composer_text_with_pending(), "main draft");
    app.chat_widget.apply_external_edit(String::new());
    app.chat_widget.handle_key_event(stash);
    assert_eq!(app.chat_widget.composer_text_with_pending(), "main stash");
    let side = &mut app.view_for_thread_mut(child).unwrap().chat_widget;
    assert_eq!(side.composer_text_with_pending(), "side draft");
    side.apply_external_edit(String::new());
    side.handle_key_event(stash);
    assert_eq!(side.composer_text_with_pending(), "side stash");
    server.shutdown().await?;
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_cli_restart_waits_for_daemon_handoff_and_keeps_edits() -> anyhow::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;

    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    app.config.check_for_update_on_startup = false;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    let home = app.config.codex_home.to_path_buf();
    let daemon = home.join("app-server-daemon");
    std::fs::create_dir_all(&daemon)?;
    let journal = daemon.join("daemon.handoff.json");
    std::fs::write(&journal, b"{}")?;
    let mut session = test_thread_session(codex_protocol::ThreadId::new(), home.clone());
    let saved = home.join("saved");
    std::fs::write(&saved, b"saved")?;
    session.rollout_path = Some(saved);
    app.configure_test_session_quiet(session.clone());
    let mut updates = Updates::new(&app);
    let candidate = home.join("packages/agoodkind/current/bin/codex");
    updates.countdown = Some(Countdown::start(candidate.clone(), Instant::now()));
    app.chat_widget.apply_external_edit("draft".into());
    assert!(updates.update(&mut app, false, true, false, None).is_none());
    app.chat_widget
        .apply_external_edit("edited while waiting".into());
    std::fs::rename(&journal, daemon.join("daemon.handoff.last.json"))?;
    updates.tick().await;
    let restart = updates.update(&mut app, false, true, false, None).unwrap();
    let envelope = serde_json::to_value(restart)?;
    assert_eq!(envelope["candidate"], serde_json::to_value(candidate)?);
    let saved: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
    let (mut resumed, _events, _ops) = make_test_app_with_channels().await;
    resumed.configure_test_session_quiet(session);
    resumed.chat_widget.restore_restart_input(saved.input)?;
    assert_eq!(
        resumed.chat_widget.composer_text_with_pending(),
        "edited while waiting"
    );
    Ok(())
}
