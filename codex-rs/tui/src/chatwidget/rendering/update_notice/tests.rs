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
        "◉ Codex will restart in approximately 10 seconds · F6 to postpone"
    );
    assert_eq!(colors, [crate::style::accent_color()]);
    assert!(start.join(" ").contains("Unsent draft"));
    assert!(cursor.is_some());
    let (last, _, _) = render(Some(RestartNotice::Countdown(1)), 44, Some(&gap));
    assert_eq!(last[0], "");
    assert_eq!(
        last[1..3].join(" "),
        "◉ Codex will restart in approximately 1 second · F6 to postpone"
    );
    let (waiting, _, _) = render(Some(RestartNotice::Waiting), 90, Some(&gap));
    assert_eq!(waiting[..2], ["", "◉ F6 to postpone update"]);
    let (inline, _, _) = render(Some(RestartNotice::Countdown(10)), 90, None);
    assert_eq!(inline[0], start[1]);
    let (updating, colors, cursor) = render(Some(RestartNotice::Updating), 90, Some(&gap));
    assert_eq!(updating[..2], ["", "◉ Updating Codex…"]);
    assert_eq!(updating.len(), start.len());
    assert_eq!(updating.join(" ").trim(), "◉ Updating Codex…");
    assert_eq!(colors, [crate::style::accent_color()]);
    assert_eq!(cursor, None);
    assert_eq!(render(None, 90, Some(&gap)), original);
}
