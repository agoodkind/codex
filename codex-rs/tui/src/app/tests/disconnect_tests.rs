//! Offline editing, uncertain submissions, and stale events never consume local work.

use super::*;
use crate::app::reconnect::ReconnectPresentation;
use crate::app_server_session::ThreadParamsMode;
use crate::bottom_pane::TerminalTitleItem;
use crate::chatwidget::tests::helpers::normalize_agent_center_snapshot;
use codex_app_server_client::AppServerEvent;
use codex_app_server_protocol::JSONRPCErrorError;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCRequest;
use futures::SinkExt;
use futures::StreamExt;
use pretty_assertions::assert_eq;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

pub(super) fn normalize_reconnect_status(popup: &str) -> String {
    let status =
        regex_lite::Regex::new(r"(?m)^[•◦] (Reconnecting to server…) \([\dhms ]+\)").unwrap();
    normalize_snapshot_paths(status.replace(popup, "• ${1} (<elapsed>)").into_owned())
}

#[tokio::test]
async fn lost_mutation_reply_preserves_work_without_resubmitting() -> Result<()> {
    let (mut app, mut events, mut ops) = make_test_app_with_channels().await;
    let id = ThreadId::new();
    app.bind_thread_view(Some(id));
    app.bind_task_root(id);
    app.configure_test_thread(id);
    app.ensure_thread_channel(id)
        .store
        .lock()
        .await
        .set_active_turn_id("finished".into());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?;
    app.app_server_target = AppServerTarget::Remote {
        endpoint: endpoint.clone(),
    };
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await?;
        let mut steered_message = None;
        serve_reconnect_requests(tokio_tungstenite::accept_async(stream).await?, |request| {
            let params = request.params.unwrap();
            let message_id = params["clientUserMessageId"]
                .as_str()
                .expect("submission ID");
            if request.method == "turn/steer" {
                assert_eq!(params["expectedTurnId"], "finished");
                steered_message = Some(message_id.to_owned());
                return std::future::ready(Some(
                    json!({"error": {"code": -32600, "message": "no active turn to steer"}}),
                ));
            }
            assert_eq!(request.method, "turn/start");
            assert_eq!(steered_message.as_deref(), Some(message_id));
            std::future::ready(None)
        })
        .await
    });
    let mut session = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        crate::connect_remote_app_server(endpoint).await?,
        ThreadParamsMode::Remote,
    );
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.chat_widget
        .restore_user_message_to_composer("only once".into());
    app.chat_widget
        .handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let op = next_user_turn_op(&mut ops);
    app.chat_widget
        .set_queue_autosend_suppressed(/*suppressed*/ true);
    app.chat_widget
        .restore_user_message_to_composer("queued before disconnect".into());
    app.chat_widget
        .handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    app.chat_widget
        .restore_user_message_to_composer("keep this draft".into());
    let overview = app.agents_overview_view(Vec::new(), /*selected_thread_id*/ None);
    app.chat_widget.show_bottom_pane_view(Box::new(overview));
    app.chat_widget.show_selection_view(SelectionViewParams {
        items: vec![SelectionItem {
            name: "Stale server action".into(),
            actions: vec![Box::new(|tx| tx.send(AppEvent::CodexOp(Op::Interrupt)))],
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(matches!(
        app.handle_event(&mut tui, &mut session, AppEvent::CodexOp(op))
            .await?,
        AppRunControl::Continue
    ));
    assert!(app.reconnect.offline);
    assert!(!app.chat_widget.has_active_view());
    for key in [
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('D'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE),
    ] {
        assert!(matches!(
            app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(key))
                .await?,
            AppRunControl::Continue
        ));
    }
    assert_eq!(
        app.chat_widget.composer_text_with_pending(),
        "keep this draft!"
    );
    assert!(app.chat_widget.has_queued_follow_up_messages());
    app.chat_widget
        .set_queue_autosend_suppressed(/*suppressed*/ false);
    assert!(!app.chat_widget.maybe_send_next_queued_input());
    app.handle_event(&mut tui, &mut session, AppEvent::NewSession { name: None })
        .await?;
    assert_eq!(app.current_displayed_thread_id(), Some(id));
    while let Ok(event) = events.try_recv() {
        app.handle_event(&mut tui, &mut session, event).await?;
    }
    let history = tokio::time::timeout(Duration::from_secs(/*secs*/ 5), async {
        loop {
            if let Ok(text) =
                tokio::fs::read_to_string(app.config.codex_home.join("history.jsonl")).await
                && let Ok(entry) =
                    serde_json::from_str::<codex_message_history::HistoryEntry>(&text)
            {
                break entry;
            }
            tokio::time::sleep(Duration::from_millis(/*millis*/ 10)).await;
        }
    })
    .await?;
    assert_eq!(
        (history.session_id, history.text),
        (id.to_string(), "only once".into())
    );
    assert_snapshot!(
        "offline_draft",
        format!(
            "{}\n{}",
            lines_to_single_string(
                &app.transcript_cells
                    .last()
                    .unwrap()
                    .display_lines(/*width*/ 80)
            ),
            normalize_reconnect_status(&render_bottom_popup(&app.chat_widget, /*width*/ 80))
        )
    );
    let mut keymap = codex_config::types::TuiKeymap::default();
    keymap.chat.edit_queued_message = Some(codex_config::types::KeybindingsSpec::One(
        codex_config::types::KeybindingSpec("ctrl-x up".into()),
    ));
    let runtime =
        RuntimeKeymap::from_config(&keymap).map_err(|error| color_eyre::eyre::eyre!(error))?;
    app.chat_widget.apply_keymap_update(keymap, &runtime);
    app.keymap = runtime;
    for key in [
        KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
    ] {
        app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(key))
            .await?;
    }
    assert_eq!(
        app.chat_widget.composer_text_with_pending(),
        "queued before disconnect"
    );
    assert_eq!(app.chat_widget.queued_user_message_texts(), ["only once"]);
    assert!(
        app.chat_widget
            .capture_thread_input_state()
            .is_some_and(|input| input.has_unconfirmed_messages())
    );
    let paste = "copied text ".repeat(/*n*/ 92);
    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Paste(paste.clone()))
        .await?;
    assert_eq!(
        app.chat_widget.composer_text_with_pending(),
        format!("queued before disconnect{paste}")
    );
    let rendered = render_bottom_popup(&app.chat_widget, /*width*/ 80);
    let draft = rendered
        .split_once("› ")
        .unwrap()
        .1
        .split("\n\n")
        .next()
        .unwrap();
    assert_snapshot!("offline_expanded_paste", draft);
    assert!(ops.try_recv().is_err());
    for character in ['c', 'C', 'd', 'D'] {
        if character.eq_ignore_ascii_case(&'d') {
            app.handle_tui_event(
                &mut tui,
                &mut session,
                TuiEvent::Key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)),
            )
            .await?;
        }
        assert!(matches!(
            app.handle_tui_event(
                &mut tui,
                &mut session,
                TuiEvent::Key(KeyEvent::new(
                    KeyCode::Char(character),
                    KeyModifiers::CONTROL
                ))
            )
            .await?,
            AppRunControl::Exit(ExitReason::UserRequested)
        ));
    }
    for command in ["/exit", "/quit", "/q"] {
        app.chat_widget
            .restore_user_message_to_composer(command.into());
        if command == "/q" {
            app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Enter.into()))
                .await?;
            assert!(
                !std::iter::from_fn(|| events.try_recv().ok())
                    .any(|e| matches!(e, AppEvent::Exit(_)))
            );
            app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Down.into()))
                .await?;
        }
        app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Enter.into()))
            .await?;
        let exit = std::iter::from_fn(|| events.try_recv().ok())
            .find(|event| matches!(event, AppEvent::Exit(_)))
            .expect("quit command should request exit");
        assert!(matches!(
            app.handle_event(&mut tui, &mut session, exit).await?,
            AppRunControl::Exit(ExitReason::UserRequested)
        ));
    }
    session.shutdown().await?;
    assert_eq!(
        server.await??,
        vec!["initialize", "turn/steer", "turn/start"]
    );
    Ok(())
}

#[tokio::test]
async fn disconnected_command_center_keeps_input_and_blocks_actions() -> Result<()> {
    let (mut app, mut events, _) = make_test_app_with_channels().await;
    let mut session = crate::start_embedded_app_server_for_picker(&app.config).await?;
    assert!(!app.begin_reconnect(), "embedded behavior stays unchanged");
    app.app_server_target = AppServerTarget::Remote {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9")?,
    };
    let view = app.agents_overview_view(Vec::new(), /*selected_thread_id*/ None);
    app.chat_widget.show_bottom_pane_view(Box::new(view));
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::F(3).into()))
        .await?;
    app.handle_tui_event(
        &mut tui,
        &mut session,
        TuiEvent::Paste("search query".into()),
    )
    .await?;
    assert!(app.begin_reconnect());
    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Paste("!".into()))
        .await?;
    let searching =
        normalize_agent_center_snapshot(render_bottom_popup(&app.chat_widget, /*width*/ 100));
    assert!(searching.contains("Search › search query!"));
    for key in [
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
    ] {
        app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(key))
            .await?;
    }
    app.handle_tui_event(
        &mut tui,
        &mut session,
        TuiEvent::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
    )
    .await?;
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::NewAgentsOverviewSession { .. }
                | AppEvent::NewAgentsOverviewWorktree { .. }
                | AppEvent::OpenResumePicker
                | AppEvent::ForkAgentsOverviewThread { .. }
        ))
    );
    assert!(app.chat_widget.has_active_view());
    assert!(!render_bottom_popup(&app.chat_widget, /*width*/ 100).contains("Search ›"));
    assert_snapshot!("offline_command_center", searching);
    session.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn disconnected_config_panel_keeps_input() -> Result<()> {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut session = crate::start_embedded_app_server_for_picker(&app.config).await?;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.chat_widget
        .restore_user_message_to_composer("/config".into());

    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Enter.into()))
        .await?;
    let refresh = events.try_recv()?;
    assert!(matches!(refresh, AppEvent::RefreshConfigReasoningSummary));
    assert!(app.chat_widget.has_active_view());
    app.app_server_target = AppServerTarget::Remote {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9")?,
    };
    assert!(app.begin_reconnect());
    assert!(app.chat_widget.has_active_view());

    app.handle_tui_event(
        &mut tui,
        &mut session,
        TuiEvent::Key(KeyCode::Char('/').into()),
    )
    .await?;
    app.handle_tui_event(
        &mut tui,
        &mut session,
        TuiEvent::Key(KeyCode::Char('t').into()),
    )
    .await?;
    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Paste("heme".into()))
        .await?;

    assert!(render_bottom_popup(&app.chat_widget, /*width*/ 80).contains("\n  Search › theme\n"));

    assert_eq!(app.chat_widget.local_settings.tui.terminal_title, None);
    app.chat_widget
        .preview_terminal_title(vec![TerminalTitleItem::Project]);
    app.chat_widget.show_selection_view(SelectionViewParams {
        allow_input_when_disconnected: true,
        on_cancel: Some(Box::new(|tx| {
            tx.send(AppEvent::TerminalTitleSetupCancelled)
        })),
        ..SelectionViewParams::picker()
    });
    assert!(matches!(
        app.handle_tui_event(
            &mut tui,
            &mut session,
            TuiEvent::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL))
        )
        .await?,
        AppRunControl::Continue
    ));
    assert_eq!(app.chat_widget.local_settings.tui.terminal_title, None);
    assert!(matches!(
        events.try_recv(),
        Ok(AppEvent::TerminalTitleSetupCancelled)
    ));

    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Esc.into()))
        .await?;
    app.chat_widget
        .open_model_popup_with_presets(crate::test_support::TEST_MODEL_PRESETS.clone());
    app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Enter.into()))
        .await?;
    assert!(!app.chat_widget.has_active_view());
    assert!(events.try_recv().is_err());
    session.shutdown().await?;
    Ok(())
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn ag_live_voice_reconnect_keeps_the_original_handle_twice() -> Result<()> {
    for background in [false, true] {
        Box::pin(reconnect_voice(background)).await?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn reconnect_voice(background: bool) -> Result<()> {
    use codex_realtime_webrtc::MediaTicket;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("media");
    let socket = tokio::net::UnixListener::bind(&path)?;
    let ticket: MediaTicket = serde_json::from_value(json!({
        "path":path,"generation":1,"client":vec![1_u8;16],"worker":vec![2_u8;16],
        "controls":{"microphoneMuted":false,"speakerSuppressed":false}
    }))?;
    let media = tokio::spawn(async move {
        let (mut connection, _) = socket.accept().await?;
        let mut proof = [0; 16];
        connection.read_exact(&mut proof).await?;
        assert_eq!(proof, [1; 16]);
        connection.write_all(&[2; 16]).await?;
        assert_eq!(connection.read_u8().await?, 1);
        let state =
            serde_json::to_vec(&json!({"State":[{"microphonePeak":0,"speakerPeak":0},null]}))?;
        while let Ok(size) = connection.read_u32().await {
            let mut command = vec![0; size as usize];
            connection.read_exact(&mut command).await?;
            connection.write_u32(state.len() as u32).await?;
            connection.write_all(&state).await?;
        }
        Ok::<_, color_eyre::Report>(())
    });
    let (handle, commit) = ticket
        .attach()
        .await
        .map_err(|error| color_eyre::eyre::eyre!("{error}"))?;
    commit.send(()).expect("media confirmation");

    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut session = crate::start_embedded_app_server_for_picker(&app.config).await?;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let backend = session.backend_id();
    let voice = ThreadId::new();
    let call = "rtc_original";
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint,
        allow_embedded_fallback: false,
    };
    app.config.model = Some("gpt-test".into());
    app.bind_test_backend(backend);
    app.bind_thread_view(Some(voice));
    app.bind_task_root(voice);
    app.configure_test_thread_quiet(voice);
    app.chat_widget
        .install_managed_voice_for_test(voice, call, handle.clone());
    app.chat_widget
        .restore_realtime_transcript_cells(std::collections::VecDeque::from([
            crate::chatwidget::RealtimeTranscriptRecord {
                role: "user".into(),
                text: "unfinished".into(),
                complete: false,
                before_turn_id: None,
            },
        ]));
    if background {
        let displayed = ThreadId::new();
        let (replacement, _, _, _) = make_chatwidget_manual_with_sender().await;
        app.replace_chat_widget(replacement);
        app.bind_thread_view(Some(displayed));
        app.bind_task_root(displayed);
        app.configure_test_thread_quiet(displayed);
    }
    let displayed = app.current_displayed_thread_id();
    let provider = app.chat_widget.quota_provider_id().to_owned();
    let cwd = app.config.cwd.clone();
    let serve = async |matched: bool| {
        let (stream, _) = listener.accept().await?;
        serve_reconnect_requests(tokio_tungstenite::accept_async(stream).await?,|request|{
            let id=request.params.as_ref().map(|params|params["threadId"].clone());
            let thread=json!({
                "id":id,"sessionId":id,"preview":"saved","ephemeral":false,
                "modelProvider":provider,"createdAt":1,"updatedAt":2,
                "status":{"type":"idle"},"cwd":cwd,"cliVersion":"0.0.0","source":"cli","turns":[]
            });
            std::future::ready(Some(match request.method.as_str(){
                "thread/resume"=>json!({"result":{
                    "thread":thread,"model":"gpt-test","modelProvider":provider,"cwd":cwd,
                    "approvalPolicy":"never","approvalsReviewer":"user","sandbox":{"type":"readOnly"},"reasoningEffort":null
                }}),
                "thread/read"=>json!({"result":{"thread":thread}}),
                "thread/list"|"thread/loaded/list"=>json!({"result":{"data":[],"nextCursor":null}}),
                "thread/goal/get"=>json!({"result":{"goal":null}}),
                "thread/timeline/list"=>{
                    assert_eq!(id,Some(json!(voice)));
                    let active=if matched{call}else{"rtc_other"};
                    json!({"result":{"data":[],"nextCursor":null,"activeRealtimeSessionAtPageStart":active}})
                }
                method=>panic!("unexpected reconnect request: {method}"),
            }))
        }).await
    };
    let client = async {
        for round in 0..=2 {
            if round < 2 || background {
                for retiring in [true, false] {
                    app.update_thread_server(
                        backend,
                        &codex_app_server_protocol::ThreadServerChangedNotification {
                            thread_id: voice.to_string(),
                            version: format!("1.0.0+ag.{round}"),
                            retiring,
                            updating: false,
                        },
                    );
                }
            }
            assert!(app.begin_reconnect());
            if round == 2 && !background {
                break;
            }
            assert_eq!(app.voice_owner_thread_id(), Some(voice));
            let connected = app.prepare_reconnect(&session).await?;
            Box::pin(app.finish_reconnect(
                &mut tui,
                &mut session,
                &mut events,
                connected,
                CODEX_CLI_VERSION,
            ))
            .await?;
            assert_eq!(app.current_displayed_thread_id(), displayed);
            if round == 2 {
                break;
            }
            assert_eq!(app.voice_owner_thread_id(), Some(voice));
            let live = app
                .voice_widget_for_thread(voice)
                .expect("original voice owner");
            let records = live.realtime_transcript_cells_for_replay();
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].text, "unfinished");
            live.toggle_realtime_microphone();
            let state = handle
                .media_ticket([3; 16], [4; 16])
                .map_err(|error| color_eyre::eyre::eyre!("{error}"))?;
            assert_eq!(
                serde_json::to_value(state)?["controls"]["microphoneMuted"],
                round == 0
            );
            assert!(handle.can_transfer_media());
        }
        assert_eq!(app.voice_owner_thread_id(), None);
        assert!(!handle.can_transfer_media());
        session.shutdown().await?;
        media.await??;
        Ok::<_, color_eyre::Report>(())
    };
    let servers = async {
        tokio::try_join!(biased;serve(true),serve(true),serve(false))?;
        std::future::pending::<Result<()>>().await
    };
    tokio::select! {
        biased;
        result=servers=>result,
        result=tokio::time::timeout(Duration::from_secs(10),Box::pin(client))=>result?,
    }
}

#[tokio::test]
async fn remote_disconnect_retires_voice_before_reconnecting() -> Result<()> {
    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let thread_id = ThreadId::new();
    app.bind_thread_view(Some(thread_id));
    app.configure_test_thread_quiet(thread_id);
    app.app_server_target = AppServerTarget::Remote {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9")?,
    };
    crate::chatwidget::activate_voice_for_thread(&mut app.chat_widget, thread_id);
    assert!(app.chat_widget.is_current_realtime_attempt(
        thread_id, /*attempt_id*/ 0, /*input_generation*/ 0
    ));

    let (replacement, _, _, _) = make_chatwidget_manual_with_sender().await;
    app.replace_chat_widget(replacement);
    app.bind_thread_view(/*thread_id*/ None);
    let (mut session, _, proxy) =
        super::session_lifecycle_requests::start_recording_remote_app_server(&app.config).await?;
    proxy.abort();
    assert!(proxy.await.unwrap_err().is_cancelled());
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.handle_event(
        &mut tui,
        &mut session,
        AppEvent::CodexOp(Op::RealtimeConversationStop { thread_id }),
    )
    .await?;
    assert_eq!(
        (app.voice_owner_thread_id(), app.active_thread_id()),
        (None, None)
    );
    assert_eq!(
        (
            app.reconnect.offline,
            app.chat_widget.is_current_realtime_attempt(
                thread_id, /*attempt_id*/ 0, /*input_generation*/ 0
            ),
        ),
        (true, false)
    );
    assert!(app.begin_reconnect());
    assert!(!app.chat_widget.is_current_realtime_attempt(
        thread_id, /*attempt_id*/ 0, /*input_generation*/ 0
    ));
    session.shutdown().await?;
    Ok(())
}

// Common framing/bootstrap for both transports. Returning None deliberately loses a reply.
pub(super) async fn serve_reconnect_requests<S, F>(
    socket: tokio_tungstenite::WebSocketStream<S>,
    respond: impl FnMut(JSONRPCRequest) -> F,
) -> Result<Vec<String>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    F: std::future::Future<Output = Option<serde_json::Value>>,
{
    serve_reconnect_requests_with_config(
        socket,
        json!({"result": {"config": {}, "origins": {}, "layers": []}}),
        respond,
    )
    .await
}

async fn serve_reconnect_requests_with_config<S, F>(
    mut socket: tokio_tungstenite::WebSocketStream<S>,
    config_read: serde_json::Value,
    mut respond: impl FnMut(JSONRPCRequest) -> F,
) -> Result<Vec<String>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    F: std::future::Future<Output = Option<serde_json::Value>>,
{
    let mut methods = Vec::new();
    while let Some(Ok(frame)) = socket.next().await {
        let Message::Text(text) = frame else { continue };
        let JSONRPCMessage::Request(request) = serde_json::from_str(&text)? else {
            continue;
        };
        methods.push(request.method.clone());
        let request_id = request.id.clone();
        if config_read.is_null() && request.method == "thread/resume" {
            // Leave less than the policy read's two-second timeout for the stalled request.
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(/*secs*/ 119)).await;
            tokio::time::resume();
        }
        let response = match request.method.as_str() {
            "initialize" => Some(json!({"result": {"userAgent": "reconnect-test/2.0.0"}})),
            "account/read" => {
                Some(json!({"result": {"account": null, "requiresOpenaiAuth": false}}))
            }
            "modelProvider/list" => {
                Some(json!({"error": {"code": -32601, "message": "Method not found"}}))
            }
            "model/list" => Some(json!({"result": {"data": [], "nextCursor": null}})),
            "collaborationMode/list" => Some(json!({"result": {"data": []}})),
            "configRequirements/read" => Some(json!({"result": {"requirements": null}})),
            "config/read" if config_read.is_null() => continue,
            "config/read" => Some(config_read.clone()),
            _ => respond(request).await,
        };
        let Some(mut response) = response else {
            socket.close(None).await?;
            break;
        };
        response["id"] = json!(request_id);
        socket
            .send(Message::Text(response.to_string().into()))
            .await?;
    }
    Ok(methods)
}

// [ag] A local daemon can still serve saved history after closing turn admission.
#[tokio::test]
async fn ag_resume_during_update_replays_history_and_restores_the_draft() -> Result<()> {
    resume_during_update(false, ResumeRefusal::Draining).await?;
    resume_during_update(true, ResumeRefusal::Draining).await
}

#[tokio::test]
async fn ag_handoff_retries_the_previous_writer_and_preserves_an_unsent_image() -> Result<()> {
    resume_during_update(false, ResumeRefusal::PreviousWriter).await
}

#[tokio::test]
async fn ag_resume_retries_server_updating_without_a_prior_notice() -> Result<()> {
    resume_during_update(false, ResumeRefusal::Updating).await
}

#[tokio::test]
async fn ag_daemon_update_does_not_hide_an_independent_writer() -> Result<()> {
    resume_during_update(false, ResumeRefusal::ExternalWriter).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResumeRefusal {
    Draining,
    Updating,
    PreviousWriter,
    ExternalWriter,
}

async fn resume_during_update(disconnect_during_read: bool, refusal: ResumeRefusal) -> Result<()> {
    use crate::app_server_session::ResumeModelSettings;
    use crate::backend_id::BackendId;

    let (mut app, mut events, mut ops) = make_test_app_with_channels().await;
    let id = ThreadId::new();
    let owner = BackendId::new();
    let cwd = app.config.cwd.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: endpoint.clone(),
        allow_embedded_fallback: false,
    };
    app.bind_test_backend(owner);
    if refusal == ResumeRefusal::ExternalWriter {
        app.set_daemon_updating(owner, true);
    } else if refusal == ResumeRefusal::PreviousWriter {
        app.configure_test_thread_quiet(id);
        app.update_thread_server(
            owner,
            &codex_app_server_protocol::ThreadServerChangedNotification {
                thread_id: id.to_string(),
                version: "1.0.0+ag.15".into(),
                retiring: true,
                updating: false,
            },
        );
    }
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(id));
    app.chat_widget.view_id().set_parked_key(None);
    app.config.model = Some("gpt-test".into());
    let thread = json!({
        "id": id, "sessionId": id, "preview": "Saved message", "ephemeral": false,
        "modelProvider": "test-provider", "createdAt": 1, "updatedAt": 2,
        "status": {"type": "idle"}, "cwd": cwd, "cliVersion": "0.0.0", "source": "cli",
        "turns": [test_turn("saved", TurnStatus::Completed, vec![ThreadItemPayload::UserMessage {
            id: "input".into(), client_id: None, content: vec![UserInput::Text { text: "Saved message".into(), text_elements: Vec::new() }],
        }])]
    });
    let serve = |draining: bool| {
        let thread = thread.clone();
        let cwd = cwd.clone();
        let listener = &listener;
        async move {
            let (stream, _) = listener.accept().await?;
            serve_reconnect_requests(tokio_tungstenite::accept_async(stream).await?, |request| {
                std::future::ready(match request.method.as_str() {
                    "thread/read" if draining && disconnect_during_read => {
                        if request.params.unwrap()["includeTurns"] == true {
                            return std::future::ready(None);
                        }
                        let mut metadata = thread.clone();
                        metadata["turns"] = json!([]);
                        Some(json!({"result":{"thread":metadata}}))
                    }
                    "thread/read" => Some(json!({"result":{"thread":thread}})),
                    "thread/resume" if refusal == ResumeRefusal::ExternalWriter
                        || (draining && refusal == ResumeRefusal::PreviousWriter) => Some(json!({"error":{
                        "code": -32600, "message": "thread already has an active writer"
                    }})),
                    "thread/resume" if draining && refusal == ResumeRefusal::Updating => Some(json!({"error":{
                        "code": -32600, "message": "Try again later", "data":{"reason":"serverUpdating"}
                    }})),
                    "thread/resume" if draining => Some(json!({"error":{
                        "code": -32600, "message": "Try again later", "data":{"reason":"serverShuttingDown"}
                    }})),
                    "thread/resume" => {
                        let params = request.params.unwrap();
                        assert_eq!(params["threadId"], id.to_string());
                        assert_eq!(params["model"], "gpt-test");
                        assert_eq!(params["config"]["model_reasoning_effort"], "high");
                        if refusal == ResumeRefusal::PreviousWriter {
                            assert!(!params["approvalPolicy"].is_null());
                        }
                        Some(json!({"result":{"thread":thread, "model":"gpt-test",
                            "modelProvider":"test-provider", "cwd":cwd, "approvalPolicy":"never",
                            "approvalsReviewer":"user", "sandbox":{"type":"dangerFullAccess"},
                            "reasoningEffort":null}}))
                    }
                    "thread/list" | "thread/loaded/list" => Some(json!({"result":{"data":[],"nextCursor":null}})),
                    "thread/goal/get" => Some(json!({"result":{"goal":null}})),
                    method => panic!("Unexpected request during resume: {method}"),
                })
            }).await
        }
    };
    let client = async {
        let mut session = AppServerSession::new(
            owner,
            crate::connect_remote_app_server(endpoint).await?,
            ThreadParamsMode::Embedded,
        );
        let mut tui = crate::tui::test_support::make_test_tui()?;
        let config = app.config.clone();
        let local = app.local_settings.clone();
        let model = ResumeModelSettings::Launch {
            model: Some("gpt-test".into()),
            effort: Some(json!("high")),
        };
        let (started, view) = if refusal == ResumeRefusal::PreviousWriter {
            // Only a launch can request permission overrides.
            let permissions = crate::resume_permissions::ResumePermissions {
                approval_policy: true,
                ..Default::default()
            };
            let error = session
                .resume_thread_with_permission_overrides(
                    &local,
                    config.clone(),
                    id,
                    model.clone(),
                    permissions,
                )
                .await
                .err()
                .expect("expected the previous writer");
            let mut view = thread_open::ThreadOpenState::from_error(
                &error,
                id,
                &session,
                &app.app_event_tx,
                &model,
                permissions,
            )
            .expect("defer the original launch");
            let history = view.read_history(&mut session, &config, &local, id).await?;
            (history, view)
        } else {
            Box::pin(app.open_thread_for_navigation(
                &mut tui,
                &mut session,
                (&config, &local),
                id,
                model,
            ))
            .await?
        };
        assert!(started.session.read_only_history);
        if disconnect_during_read {
            assert!(started.turns.is_empty());
        } else {
            assert_eq!(started.turns[0].id, "saved");
        }
        app.chat_widget.initial_user_message = Some("Unsent prompt".into());
        view.prepare_widget(&mut app.chat_widget);
        if refusal != ResumeRefusal::Draining {
            app.chat_widget.attach_images(
                [PathBuf::from("diagram.png")],
                crate::chatwidget::ClipboardPasteContext::Composer,
            );
        }
        app.enqueue_primary_thread_session(started.session, started.turns)
            .await?;
        view.apply(&mut app, id);
        if refusal == ResumeRefusal::ExternalWriter {
            assert!(!app.reconnect.offline);
            assert!(app.chat_widget.is_external_writer_view());
            assert!(app.begin_reconnect());
        }
        assert!(app.reconnect.offline);
        assert_eq!(app.reconnect_thread_id(), Some(id));
        let notice = render_bottom_popup(&app.chat_widget, 80);
        if refusal != ResumeRefusal::ExternalWriter {
            assert!(notice.contains("Updating Codex"), "{notice}");
            assert!(!notice.contains("open in another app"));
            app.handle_tui_event(
                &mut tui,
                &mut session,
                TuiEvent::Paste(" while offline".into()),
            )
            .await?;
            app.handle_tui_event(&mut tui, &mut session, TuiEvent::Key(KeyCode::Enter.into()))
                .await?;
        }
        let draft = app.chat_widget.composer_draft_snapshot();
        if refusal != ResumeRefusal::ExternalWriter {
            assert!(draft.text.contains(" while offline"), "{}", draft.text);
        }
        let connected = app.prepare_reconnect(&session).await?;
        app.finish_reconnect(
            &mut tui,
            &mut session,
            &mut events,
            connected,
            CODEX_CLI_VERSION,
        )
        .await?;
        assert!(!app.reconnect.offline);
        assert!(!app.chat_widget.daemon_updating());
        assert_eq!(
            app.chat_widget.is_external_writer_view(),
            refusal == ResumeRefusal::ExternalWriter
        );
        assert_eq!(
            app.thread_unavailable(id),
            refusal == ResumeRefusal::ExternalWriter
        );
        assert_eq!(app.current_displayed_thread_id(), Some(id));
        let restored = app.chat_widget.composer_draft_snapshot();
        assert!(restored.text.contains("Unsent prompt"));
        assert_eq!(restored.text, draft.text);
        assert_eq!(
            restored.local_images.len(),
            usize::from(refusal != ResumeRefusal::Draining)
        );
        assert_eq!(restored.local_images, draft.local_images);
        assert!(
            !std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::UserTurn { .. }))
        );
        session.shutdown().await?;
        Ok::<_, color_eyre::Report>(())
    };
    // The old connection can outlive the replacement. Stop serving when the client finishes.
    let servers = async {
        tokio::try_join!(biased; serve(true), serve(false))?;
        std::future::pending::<Result<()>>().await
    };
    tokio::select! {
        biased;
        result = servers => result,
        result = tokio::time::timeout(Duration::from_secs(5), Box::pin(client)) => result?,
    }
}

#[tokio::test]
async fn ag_handoff_timeout_keeps_retrying_and_preserves_the_draft() -> Result<()> {
    let (mut app, _, mut ops) = make_test_app_with_channels().await;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let owner = crate::backend_id::BackendId::new();
    let id = ThreadId::new();
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?,
        allow_embedded_fallback: false,
    };
    drop(listener);
    app.bind_test_backend(owner);
    app.configure_test_thread_quiet(id);
    app.bind_thread_view(Some(id));
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(id));
    app.chat_widget.view_id().set_parked_key(None);
    app.chat_widget.handle_paste("keep editing".into());
    app.update_thread_server(
        owner,
        &codex_app_server_protocol::ThreadServerChangedNotification {
            thread_id: id.to_string(),
            version: "1.0.0+ag.15".into(),
            retiring: true,
            updating: true,
        },
    );
    assert!(app.begin_reconnect());
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    let error = crate::app::reconnect::reconnect(
        owner,
        app.app_server_target.clone(),
        app.config.clone(),
        app.local_settings.clone(),
        app.chat_widget.statusline_feature_enabled,
        Some(id),
        /*remote_cwd*/ None,
        crate::dynamic_tools_mcp::ThreadToolTransport::Dynamic,
        app.reconnect.presentation.clone(),
        Arc::clone(&app.reconnect.retry_now),
    )
    .await
    .err()
    .expect("expected an update timeout");
    assert_eq!(start.elapsed().as_secs(), 120);
    assert!(app.continue_daemon_recovery(&error));
    assert!(app.is_offline());
    assert!(!app.reconnect.failed);
    assert!(app.can_retry_reconnect());
    let frame = render_bottom_popup(&app.chat_widget, 120);
    assert!(frame.contains("Reconnecting to Codex"), "{frame}");
    assert!(frame.contains(&id.to_string()), "{frame}");
    assert!(frame.contains("keep editing"), "{frame}");
    app.retry_reconnect();
    assert!(futures::FutureExt::now_or_never(app.reconnect.retry_now.notified()).is_some());
    assert!(
        !std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::UserTurn { .. }))
    );
    Ok(())
}

#[test]
fn ag_only_resume_update_refusals_extend_reconnect() {
    for (method, reason, blocked) in [
        ("thread/resume", "serverShuttingDown", true),
        ("thread/resume", "serverUpdating", true),
        ("thread/resume", "missingThread", false),
        ("thread/start", "serverShuttingDown", false),
    ] {
        let error = color_eyre::Report::new(TypedRequestError::Server {
            method: method.to_string(),
            source: JSONRPCErrorError {
                code: -32600,
                message: "Try again later".into(),
                data: Some(json!({"reason": reason})),
            },
        });
        assert_eq!(thread_open::resume_blocked_by_update(&error), blocked);
    }
}

#[tokio::test]
async fn reconnect_rechecks_managed_statusline_before_resuming_a_saved_provider() -> Result<()> {
    use codex_config::types::StatusLineProviderId;
    use codex_config::types::StatusLineSelection;

    let disabled = |origin: &str| {
        json!({"result": {
            "config": {"features": {"tui_extensions_statusline": false}},
            "origins": {"features.tui_extensions_statusline": {"name": {"type": origin}}}
        }})
    };
    let unavailable = json!({"error": {"code": -32603, "message": "config unavailable"}});
    for (enabled_at_startup, config, allowed) in [
        (false, disabled("user"), false),
        (true, disabled("user"), true),
        (true, disabled("legacyManagedConfigTomlFromFile"), false),
        (true, disabled("legacyManagedConfigTomlFromMdm"), false),
        (true, unavailable, false),
        (true, serde_json::Value::Null, false),
    ] {
        let (mut app, mut events, _) = make_test_app_with_channels().await;
        let mut session = crate::start_embedded_app_server_for_picker(&app.config).await?;
        let mut tui = crate::tui::test_support::make_test_tui()?;
        let id = ThreadId::new();
        app.config.model = Some("gpt-test".into());
        app.bind_thread_view(Some(id));
        app.bind_task_root(id);
        app.local_settings.tui.status_line_provider =
            Some(Box::new(StatusLineSelection::Mcp(StatusLineProviderId {
                server: "fixture".into(),
                tool: "line".into(),
            })));
        app.chat_widget.local_settings.tui.status_line_provider =
            app.local_settings.tui.status_line_provider.clone();
        app.chat_widget.statusline_feature_enabled = enabled_at_startup;
        app.configure_test_thread(id);

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        app.app_server_target = AppServerTarget::Remote {
            endpoint: crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?,
        };
        assert!(app.begin_reconnect());
        let cwd = app.config.cwd.clone();
        // Changing model providers would trigger an unrelated account config read.
        let provider = app.chat_widget.quota_provider_id().to_owned();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            let thread = json!({
                "id": id, "sessionId": id, "preview": "saved", "ephemeral": false,
                "modelProvider": provider, "createdAt": 1, "updatedAt": 2,
                "status": {"type": "idle"}, "cwd": cwd, "cliVersion": "0.0.0", "source": "cli", "turns": []
            });
            serve_reconnect_requests_with_config(
                tokio_tungstenite::accept_async(stream).await?,
                config,
                |request| std::future::ready(Some(match request.method.as_str() {
                    "thread/resume" => json!({"result": {
                        "thread": thread, "model": "gpt-test", "modelProvider": provider, "cwd": cwd,
                        "approvalPolicy": "never", "approvalsReviewer": "user",
                        "sandbox": {"type": "readOnly"}, "reasoningEffort": null
                    }}),
                    "thread/read" => json!({"result": {"thread": thread}}),
                    "thread/list" | "thread/loaded/list" => json!({"result": {"data": [], "nextCursor": null}}),
                    "thread/goal/get" => json!({"result": {"goal": null}}),
                    method => panic!("unexpected reconnect request: {method}"),
                })),
            ).await
        });
        let connected = app.prepare_reconnect(&session).await?;
        crate::boxed_future!(app.finish_reconnect(
            &mut tui,
            &mut session,
            &mut events,
            connected,
            CODEX_CLI_VERSION,
        ))
        .await?;
        assert!(app.chat_widget.configured_statusline_provider().is_some());
        assert_eq!(
            std::iter::from_fn(|| events.try_recv().ok())
                .any(|event| matches!(event, AppEvent::StatuslineRead(_))),
            allowed
        );
        session.shutdown().await?;
        let methods = server.await??;
        let reads = methods
            .iter()
            .filter(|method| *method == "config/read")
            .count();
        assert_eq!(reads, usize::from(enabled_at_startup));
    }
    Ok(())
}

#[tokio::test]
async fn lost_initial_thread_reply_keeps_startup_draft_offline() -> Result<()> {
    for disconnect_first in [false, true] {
        let (mut app, _events, mut ops) = make_test_app_with_channels().await;
        app.pending_startup_thread_start = true;
        if disconnect_first {
            app.reconnect.presentation =
                ReconnectPresentation::Startup(tokio::time::Instant::now());
        }
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?;
        app.app_server_target = AppServerTarget::Remote {
            endpoint: endpoint.clone(),
        };
        app.chat_widget
            .restore_user_message_to_composer("startup draft".into());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            serve_reconnect_requests(tokio_tungstenite::accept_async(stream).await?, |request| {
                assert_eq!(request.method, "thread/start");
                std::future::ready(None)
            })
            .await
        });
        let mut session = AppServerSession::new(
            crate::backend_id::BackendId::new(),
            crate::connect_remote_app_server(endpoint).await?,
            ThreadParamsMode::Remote,
        );
        let result = crate::app_server_session::start_thread_with_request_handle(
            session.request_handle(),
            &app.local_settings,
            app.config.clone(),
            ThreadParamsMode::Remote,
            /*remote_cwd_override*/ None,
            session.thread_tool_transport(),
            crate::app_server_session::StartupLaunchChoices::default(),
        )
        .await;
        let mut tui = crate::tui::test_support::make_test_tui()?;
        if disconnect_first {
            app.handle_app_server_event(
                &session,
                AppServerEvent::Disconnected {
                    message: "connection closed".into(),
                },
            )
            .await;
        }
        let backend_id = session.backend_id();
        app.handle_event(
            &mut tui,
            &mut session,
            AppEvent::StartupThreadStarted {
                backend_id,
                result,
                cloud_environment: None,
            },
        )
        .await?;
        assert!(app.reconnect.offline);
        assert!(!app.pending_startup_thread_start);
        app.handle_tui_event(
            &mut tui,
            &mut session,
            TuiEvent::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
        )
        .await?;
        assert_eq!(
            app.chat_widget.composer_text_with_pending(),
            "startup draft"
        );
        assert!(
            !std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::UserTurn { .. }))
        );
        session.shutdown().await?;
        assert_eq!(server.await??, vec!["initialize", "thread/start"]);
    }
    Ok(())
}

#[tokio::test]
async fn rejected_initial_thread_start_reconnects_and_submits_prompt_once() -> Result<()> {
    for reject_again in [false, true] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        app.pending_startup_thread_start = true;
        app.config.model = Some("gpt-retry".into());
        app.chat_widget.initial_user_message = Some("startup prompt".into());
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        app.app_server_target = AppServerTarget::Remote {
            endpoint: crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?,
        };
        let thread_id = ThreadId::new();
        let cwd = app.config.cwd.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            serve_reconnect_requests(tokio_tungstenite::accept_async(stream).await?, |request| {
                let cwd = cwd.clone();
                async move {
                    assert_eq!(request.method, "thread/start");
                    let params = request.params.as_ref().expect("thread/start params");
                    assert_eq!(params["model"], "gpt-retry");
                    assert_eq!(params["config"]["model_reasoning_effort"], "high");
                    if reject_again {
                        return Some(json!({"error": {
                            "code": -32600,
                            "message": "Server is draining; retry after reconnecting",
                            "data": {"reason": "serverShuttingDown"}
                        }}));
                    }
                    Some(json!({"result": {
                        "thread": {
                            "id": thread_id,
                            "sessionId": thread_id,
                            "preview": "startup prompt",
                            "ephemeral": false,
                            "modelProvider": "test-provider",
                            "createdAt": 1,
                            "updatedAt": 1,
                            "status": {"type": "idle"},
                            "cwd": cwd,
                            "cliVersion": "0.0.0",
                            "source": "cli",
                            "turns": []
                        },
                        "model": "gpt-retry",
                        "modelProvider": "test-provider",
                        "serviceTier": null,
                        "cwd": cwd,
                        "approvalPolicy": "never",
                        "approvalsReviewer": "user",
                        "sandbox": {"type": "dangerFullAccess"},
                        "reasoningEffort": "high"
                    }}))
                }
            })
            .await
        });
        let mut app_server = crate::start_embedded_app_server_for_picker(&app.config).await?;
        // A close notification can arrive before the already received refusal is dispatched.
        app.handle_app_server_event(
            &app_server,
            AppServerEvent::Disconnected {
                message: "connection closed".into(),
            },
        )
        .await;
        app.handle_startup_thread_started(
            &mut app_server,
            Err(color_eyre::Report::new(TypedRequestError::Server {
                method: "thread/start".into(),
                source: JSONRPCErrorError {
                    code: -32600,
                    message: "not accepting new actions".into(),
                    data: Some(json!({"reason": "serverShuttingDown"})),
                },
            })),
        )
        .await?;
        assert!(app.reconnect.offline);
        assert!(app.pending_startup_thread_start);
        let mut tui = crate::tui::test_support::make_test_tui()?;
        app.handle_tui_event(
            &mut tui,
            &mut app_server,
            TuiEvent::Paste("startup draft".into()),
        )
        .await?;
        assert_snapshot!(
            "rejected_startup_reconnecting",
            normalize_reconnect_status(&render_bottom_popup(&app.chat_widget, /*width*/ 80))
        );

        let mut launch_choices = crate::app_server_session::StartupLaunchChoices::default();
        launch_choices.model = Some("gpt-retry".into());
        launch_choices.effort = Some(json!("high"));
        let connected = app.prepare_reconnect(&app_server).await?;
        app.finish_reconnect(
            &mut tui,
            &mut app_server,
            &mut events,
            connected,
            CODEX_CLI_VERSION,
        )
        .await?;

        assert!(!app.reconnect.offline);
        assert!(app.pending_startup_thread_start);
        let result = crate::app_server_session::start_thread_with_request_handle(
            app_server.request_handle(),
            &app.local_settings,
            app.config.clone(),
            ThreadParamsMode::Remote,
            /*remote_cwd_override*/ None,
            app_server.thread_tool_transport(),
            launch_choices,
        )
        .await;
        app.handle_startup_thread_started(&mut app_server, result)
            .await?;
        assert!(!app.pending_startup_thread_start);
        if reject_again {
            assert!(app.reconnect.offline);
            assert!(app.reconnect.failed);
            assert!(
                app.chat_widget
                    .composer_text_with_pending()
                    .contains("startup prompt")
            );
        } else {
            assert_eq!(app.root_thread_id(), Some(thread_id));
            assert_snapshot!(
                "rejected_startup_reconnected",
                normalize_snapshot_paths(render_bottom_popup(&app.chat_widget, /*width*/ 80))
            );
        }
        let submitted = std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                AppEvent::CodexOp(Op::UserTurn { items, .. }) => Some(items),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            submitted,
            if reject_again {
                Vec::new()
            } else {
                vec![vec![UserInput::Text {
                    text: "startup prompt".into(),
                    text_elements: Vec::new(),
                }]]
            }
        );
        app_server.shutdown().await?;
        let methods = server.await??;
        assert_eq!(
            methods
                .iter()
                .filter(|method| method.as_str() == "thread/start")
                .count(),
            1
        );
    }
    Ok(())
}
