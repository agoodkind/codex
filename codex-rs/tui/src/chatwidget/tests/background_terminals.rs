use super::*;

#[tokio::test]
async fn ag_background_terminal_count_only_appears_between_turns() {
    let (mut chat, _rx, _op_rx) = make_chatwidget_manual(/*model_override*/ None).await;
    let render = |chat: &ChatWidget| render_bottom_popup(chat, /*width*/ 100);
    handle_turn_started(&mut chat, "first");
    let quick = begin_unified_exec_startup(&mut chat, "quick", "1", "git status");
    let working = render(&chat);
    assert!(working.contains("Working"));
    assert!(!working.contains("background terminal"));
    end_exec(&mut chat, quick, "", "", 0);

    let long = begin_unified_exec_startup(&mut chat, "long", "2", "cargo test");
    assert!(!render(&chat).contains("background terminal"));
    handle_turn_completed(&mut chat, "first", /*duration_ms*/ None);
    assert!(render(&chat).contains("1 background terminal running"));

    handle_turn_started(&mut chat, "second");
    assert!(!render(&chat).contains("background terminal"));
    let request = chat.begin_background_terminal_restore();
    let restored = codex_app_server_protocol::ThreadBackgroundTerminal {
        item_id: "restored".into(),
        process_id: "3".into(),
        command: "cargo check".into(),
        cwd: chat.config.cwd.clone().into(),
        os_pid: None,
        cpu_percent: None,
        rss_kb: None,
    };
    chat.restore_background_terminals(request, vec![restored]);
    assert!(!render(&chat).contains("background terminal"));
    handle_turn_interrupted(&mut chat, "second");
    assert!(render(&chat).contains("2 background terminals running"));
    end_exec(&mut chat, long, "", "", 0);
    assert!(render(&chat).contains("1 background terminal running"));
    chat.track_unified_exec_process_end("restored", Some("3"));
    assert!(!render(&chat).contains("background terminal"));
}
