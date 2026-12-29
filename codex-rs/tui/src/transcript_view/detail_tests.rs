use super::*;
use crate::exec_cell::CommandOutput;
use crate::exec_cell::new_active_exec_command;
use crate::transcript_image::TranscriptImage;
use codex_app_server_protocol::CommandExecutionSource;
use pretty_assertions::assert_eq;
use ratatui::style::Modifier;
use std::time::Duration;

fn command(name: &str, output: &str) -> Arc<dyn HistoryCell> {
    let mut cell = new_active_exec_command(
        name.into(),
        vec![name.into()],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    cell.complete_call(
        name,
        CommandOutput::new(0, output.into()),
        std::time::Duration::ZERO,
    );
    Arc::new(cell)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

pub(super) fn click(
    view: &mut TranscriptView,
    cells: &[Arc<dyn HistoryCell>],
    x: u16,
    y: u16,
) -> Option<ViewAction> {
    view.handle_mouse(mouse(MouseEventKind::Down(MouseButton::Left), x, y), cells);
    view.handle_mouse(mouse(MouseEventKind::Up(MouseButton::Left), x, y), cells)
}

pub(super) fn expire_click(view: &mut TranscriptView, cells: &[Arc<dyn HistoryCell>]) {
    let deadline = view.last_click.unwrap().0 + crate::text_selection::MULTI_CLICK_INTERVAL;
    view.advance_detail_click(cells, deadline);
}

#[test]
fn ag_click_collapses_output_with_header_offscreen() {
    let cells = vec![
        command(
            "cargo",
            &"one long line of command output that wraps\n\n".repeat(30),
        ),
        cell("Next message"),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let frame = |view: &mut TranscriptView| text(&render(view, &cells, 32, 7));
    let collapsed = frame(&mut view);
    assert!(collapsed.contains("▸ Ran cargo"), "{collapsed}");
    for column in [4, 10, 31] {
        click(&mut view, &cells, 4, 0);
        let expanded = frame(&mut view);
        assert!(expanded.contains("▾ Ran cargo"), "{expanded}");
        view.scroll(&cells, 14);
        let scrolled = frame(&mut view);
        assert!(!scrolled.contains("Ran cargo"), "{scrolled}");
        let row = scrolled
            .lines()
            .position(|line| {
                if column == 31 {
                    line.trim() == "│"
                } else {
                    line.contains("wraps")
                }
            })
            .unwrap() as u16;
        click(&mut view, &cells, column, row);
        let pressed = view.last_click.unwrap().0;
        assert_eq!(
            view.advance_detail_click(&cells, pressed),
            Some(crate::text_selection::MULTI_CLICK_INTERVAL)
        );
        assert_eq!(frame(&mut view), scrolled);
        expire_click(&mut view, &cells);
        assert_eq!(frame(&mut view), collapsed);
    }
}

#[test]
fn ag_output_click_preserves_text_selection_and_scrolling() {
    let cells = vec![command("cargo", "First answer\nSecond answer")];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    turn_screen(&mut view, &cells);
    click(&mut view, &cells, 4, 0);
    let screen = turn_screen(&mut view, &cells);
    let row = screen
        .lines()
        .position(|line| line.contains("First"))
        .unwrap() as u16;
    click(&mut view, &cells, 7, row);
    click(&mut view, &cells, 7, row);
    expire_click(&mut view, &cells);
    assert_eq!(view.selected_text(&cells).as_deref(), Some("First"));
    click(&mut view, &cells, 7, row);
    expire_click(&mut view, &cells);
    assert!(view.selected_text(&cells).unwrap().contains("First answer"));
    view.handle_mouse(
        mouse(MouseEventKind::Down(MouseButton::Left), 6, row),
        &cells,
    );
    view.handle_mouse(
        mouse(MouseEventKind::Drag(MouseButton::Left), 11, row),
        &cells,
    );
    view.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 11, row),
        &cells,
    );
    assert_eq!(view.selected_text(&cells).as_deref(), Some("First"));
    click(&mut view, &cells, 9, row);
    let now = view.last_click.unwrap().0;
    view.handle_mouse(mouse(MouseEventKind::ScrollDown, 9, row), &cells);
    view.advance_detail_click(&cells, now + Duration::from_secs(1));
    assert!(turn_screen(&mut view, &cells).contains("First answer"));
}

#[test]
fn ag_expanded_commands_keep_one_bar_per_result() {
    let warning = "warning: variant `Update` is never constructed\n\n602 | Update";
    for grouped in [false, true] {
        let mut cells = vec![command("cargo", warning)];
        if grouped {
            cells.push(command("git", "clean"));
        }
        cells.push(cell("Next message"));
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells, true, None);
        let frame = |view: &mut TranscriptView| text(&render(view, &cells, 32, 20));
        let find = |screen: &str, label: &str| {
            screen
                .lines()
                .position(|s| s.contains(label))
                .unwrap_or_else(|| panic!("Missing {label} in {screen}")) as u16
        };
        let mut screen = frame(&mut view);
        if grouped {
            let row = find(&screen, "Ran 2 commands");
            assert!(view.toggle_disclosure_at(&cells, 4, row));
            screen = frame(&mut view);
        }
        let indent = if grouped { 6 } else { 4 };
        let row = find(&screen, "▸ Ran cargo");
        assert!(view.toggle_disclosure_at(&cells, indent, row));
        screen = frame(&mut view);
        let bar = format!("{}│", " ".repeat(usize::from(indent)));
        let last = find(&screen, "602 | Update");
        let first = find(&screen, "warning:");
        assert!(last > first + 2, "{screen}");
        for (y, line) in screen.lines().enumerate() {
            let body = (row + 1..=last + 1).contains(&(y as u16));
            assert_eq!(line.starts_with(&bar), body, "{screen}");
        }
        assert!(screen.contains(&format!("{bar} $ cargo")), "{screen}");
        assert!(screen.contains(&format!("{bar}\n{bar} 602")), "{screen}");
        view.begin_selection(&cells, indent + 2, first, 1);
        view.extend_selection(31, last);
        assert_eq!(view.selected_text(&cells).as_deref(), Some(warning));
    }
}

#[test]
fn ag_live_details_keep_link_positions_and_exclude_auxiliary_text() {
    let mut line = HyperlinkLine::from(Line::from("file.rs").on_green());
    line.hyperlinks
        .push(TerminalHyperlink::web(0..7, "https://example.org".into()));
    let layout = layout::activity_layout(
        ActivityTranscriptLines {
            activity: vec![line],
            auxiliary: vec!["Status".into()],
            disclosure: Some(crate::history_cell::ActivityDisclosure::Generic),
        },
        40,
        true,
        false,
        None,
    );
    for width in [40, 8, 2, 1, 40] {
        let layout = layout.rewrap(width);
        let area = Rect::new(0, 0, width, layout.row_count() as u16);
        let mut buf = Buffer::empty(area);
        layout.render(area, &mut buf, 0);
        layout.highlight(0..7, area, &mut buf, 0);
        assert_eq!(layout.disclosure_row(), Some(0));
        let end = layout.row_for_offset("file.rs\n".len()) as u16;
        assert_eq!(buf[(width - 1, 1)].bg, ratatui::style::Color::Green);
        assert_eq!(layout.text(), "file.rs\nStatus");
        for row in 0..area.height {
            let mut bars = 0;
            for col in 0..width {
                let cell = &buf[(col, row)];
                if cell.symbol() == "│" {
                    bars += 1;
                    assert!(cell.modifier.contains(Modifier::DIM));
                    assert_eq!(cell.bg, ratatui::style::Color::Reset);
                }
                let linked = layout.raw_link_at(usize::from(row), col).is_some();
                assert_eq!(cell.modifier.contains(Modifier::REVERSED), linked);
                if linked {
                    let offset = layout.position_at(usize::from(row), col);
                    assert_eq!(layout.column_for_offset(offset), col);
                }
            }
            assert_eq!(bars, usize::from(width > 1 && row > 0 && row < end));
        }
        assert!(layout.raw_link_at(1, layout.column_for_offset(0)).is_some());
    }
    let mut view = TranscriptView::default();
    view.disclosure.expanded.insert("live".into());
    view.sync_live_activity(&[], vec!["live".into()]);
    view.sync_live_layout(40, None, |_| Some(layout));
    render(&mut view, &[], 40, 8);
    assert!(
        matches!(click(&mut view, &[], 7, 1), Some(ViewAction::OpenLink(url)) if url == "https://example.org")
    );
    expire_click(&mut view, &[]);
    click(&mut view, &[], 8, 2);
    expire_click(&mut view, &[]);
    assert!(view.sync_live_activity(&[], vec!["live".into()]));
}

#[test]
fn ag_expanded_image_keeps_bar_when_scrolled() {
    let mut layout = text::detail::Detail::Result.layout(vec!["Preview".into()], Vec::new(), 24);
    layout.image = Some(Arc::new(TranscriptImage {
        protocol: crate::pets::ImageProtocol::Kitty,
        survives_history_insertion: false,
        columns: 16,
        rows: 3,
        pixels: image::RgbaImage::new(16, 3),
        cell_width: 1,
        cell_height: 1,
    }));
    let area = Rect::new(0, 0, 24, 2);
    let mut buf = Buffer::empty(area);
    layout.render(area, &mut buf, 2);
    assert_eq!(text(&buf), "    │\n    │");
    assert_eq!(images::regions(&layout).next().unwrap().1, 7);
    assert!(layout.rewrap(23).visible_image().is_none());
}

#[test]
fn ag_expanded_diff_keeps_color_inside_the_bar() {
    let patch = crate::history_cell::new_patch_event(
        codex_app_server_protocol::convert_patch_changes(
            &std::collections::HashMap::from([(
                std::path::PathBuf::from("test.rs"),
                codex_protocol::protocol::FileChange::Add {
                    content: "let value = 42;\n".into(),
                },
            )]),
            None,
        ),
        std::path::Path::new("/project"),
    );
    let plain = TextLayout::new(patch.expanded_hyperlink_lines(42), 42);
    let mut expected = Buffer::empty(Rect::new(0, 0, 42, 2));
    plain.render(expected.area, &mut expected, 0);
    let mut view = TranscriptView::default();
    view.disclosure.expanded.extend(patch.activity_ids());
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(patch)];
    let buf = render(&mut view, &cells, 48, 10);
    let screen = text(&buf);
    let row = screen
        .lines()
        .position(|line| line.contains("let value"))
        .unwrap() as u16;
    assert_eq!(buf[(4, row)].symbol(), "│");
    assert_eq!(buf[(4, row)].bg, buf[(0, row)].bg);
    for x in 0..42 {
        assert_eq!(buf[(6 + x, row)], expected[(x, 1)]);
    }
    assert!(
        view.layout(&cells, 0)
            .unwrap()
            .text()
            .ends_with("+let value = 42;")
    );
    click(&mut view, &cells, 19, row);
    expire_click(&mut view, &cells);
    assert!(turn_screen(&mut view, &cells).contains("Show details"));
}
