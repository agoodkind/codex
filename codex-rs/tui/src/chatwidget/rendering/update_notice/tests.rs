use super::*;
use crate::bottom_pane::ComposerGap;
use crate::bottom_pane::ComposerRenderOptions;
use crate::chatwidget::tests::make_chatwidget_manual_with_sender;
use crate::fork_update::set_restart_notice;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_restart_countdown_replaces_the_composer_only_during_restart() {
    let (mut widget, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    widget.handle_paste("Unsent draft".to_owned());
    let gap = ComposerGap::default();
    let render = |notice, width, composer_gap| {
        set_restart_notice(notice);
        let pane = widget.bottom_pane_renderable(ComposerRenderOptions {
            composer_gap,
            ..Default::default()
        });
        let area = Rect::new(0, 0, width, pane.desired_height(width));
        let mut buffer = Buffer::empty(area);
        pane.render(area, &mut buffer);
        let mut rows = Vec::new();
        for row in buffer.content.chunks(usize::from(width)) {
            let text = row.iter().map(|cell| cell.symbol()).collect::<String>();
            rows.push(text.trim().to_owned());
        }
        let colors = buffer
            .content
            .iter()
            .filter(|cell| cell.symbol() == "◉")
            .map(|cell| cell.fg)
            .collect::<Vec<_>>();
        (rows, colors, pane.cursor_pos(area))
    };
    let original = render(None, 90, Some(&gap));
    let (start, colors, cursor) = render(Some(RestartNotice::Countdown(10)), 90, Some(&gap));
    assert_eq!(start[0], "");
    assert_eq!(
        start[1],
        "◉ Codex will restart to install updates in 10 seconds (F6 to postpone)"
    );
    assert_eq!(colors, [crate::style::accent_color()]);
    assert!(start.join(" ").contains("Unsent draft"));
    assert!(cursor.is_some());
    let (last, _, _) = render(Some(RestartNotice::Countdown(1)), 44, Some(&gap));
    assert_eq!(last[0], "");
    assert_eq!(
        last[1..3].join(" "),
        "◉ Codex will restart to install updates in 1 second (F6 to postpone)"
    );
    let (waiting, _, _) = render(Some(RestartNotice::Waiting), 90, Some(&gap));
    assert_eq!(waiting[..2], ["", "◉ F6 to postpone update"]);
    let (inline, _, _) = render(Some(RestartNotice::Countdown(10)), 90, None);
    assert_eq!(inline[0], start[1]);
    let (pending, _, cursor) = render(Some(RestartNotice::Cancellable), 90, Some(&gap));
    let row = pending
        .iter()
        .find(|line| line.contains("Updating Codex"))
        .unwrap();
    assert!(row.ends_with("r retry   ctrl+esc cancel restart"), "{row}");
    assert_eq!(cursor, None);
    let (narrow, _, _) = render(Some(RestartNotice::Cancellable), 38, Some(&gap));
    assert!(narrow.join(" ").contains("cancel restart"));
    let (updating, colors, cursor) = render(Some(RestartNotice::Updating), 90, Some(&gap));
    let card = updating.join(" ");
    assert!(card.contains("Updating Codex"));
    assert!(!card.contains("cancel restart"));
    assert!(card.contains("Your progress has been saved"));
    assert!(card.contains("Codex will reconnect automatically."));
    assert!(!card.contains("Unsent draft"));
    assert!(colors.is_empty());
    assert_eq!(cursor, None);
    let (preparing, _, _) = render(Some(RestartNotice::Preparing), 90, Some(&gap));
    assert!(preparing.join(" ").contains("Unsent draft"));
    let (restarting, _, cursor) = render(Some(RestartNotice::Restarting), 90, Some(&gap));
    assert_eq!(restarting.join(" ").trim(), "◉ Restarting Codex…");
    assert_eq!(cursor, None);
    assert_eq!(render(None, 90, Some(&gap)), original);
}

#[tokio::test]
async fn ag_countdown_follows_working_on_the_same_row() {
    let (mut widget, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    widget.on_task_started();
    set_restart_notice(Some(RestartNotice::Countdown(10)));
    let frame = crate::chatwidget::tests::render_bottom_popup(&widget, 120);
    let countdown = "◉ Codex will restart to install updates in 10 seconds (F6 to postpone)";
    let row = frame.lines().find(|line| line.contains("Working")).unwrap();
    assert!(row.ends_with(&format!(") · {countdown}")), "{frame}");
    assert_eq!(frame.matches(countdown).count(), 1);
    set_restart_notice(None);
}

#[tokio::test(start_paused = true)]
async fn ag_update_result_expires_beside_the_background_terminal_count() {
    let (mut widget, _sender, _events, _ops) = make_chatwidget_manual_with_sender().await;
    widget
        .bottom_pane
        .set_unified_exec_processes(vec!["cargo test".into()]);
    widget.handle_paste("Unsent draft".to_owned());
    let screen = || {
        let pane = widget.bottom_pane_renderable(ComposerRenderOptions::default());
        let area = Rect::new(0, 0, 100, pane.desired_height(100));
        let mut buffer = Buffer::empty(area);
        pane.render(area, &mut buffer);
        buffer
            .content
            .chunks(100)
            .map(|row| {
                row.iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    .trim()
                    .to_owned()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let original = screen();
    assert!(original.contains("1 background terminal"), "{original}");
    set_restart_notice(Some(RestartNotice::Countdown(10)));
    let countdown = screen();
    assert!(
        countdown.contains("/stop to close\n◉ Codex will restart"),
        "{countdown}"
    );
    set_restart_notice(None);
    crate::fork_update::show_completion(
        crate::history_cell::InterruptionNotice::updated(),
        &widget.frame_requester,
    );
    tokio::time::advance(std::time::Duration::from_secs(59)).await;
    let visible = screen();
    assert!(
        visible.contains("/stop to close\n✓ Codex updated"),
        "{visible}"
    );
    assert!(visible.contains("Unsent draft"));
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    assert_eq!(screen(), original);

    use crate::history_cell::ForkNotice;
    for (notice, text) in [
        (
            ForkNotice::ConfigRejected("Invalid setting".into()),
            "Update waiting",
        ),
        (ForkNotice::InstallFailed("v1".into()), "Could not install"),
        (ForkNotice::Ready("v2".into()), "Next update installed"),
    ] {
        crate::fork_update::update_result(&notice, &widget.frame_requester);
        assert!(screen().contains(text));
        tokio::time::advance(std::time::Duration::from_secs(60)).await;
        crate::fork_update::update_result(&notice, &widget.frame_requester);
        assert_eq!(screen(), original);
    }
}
