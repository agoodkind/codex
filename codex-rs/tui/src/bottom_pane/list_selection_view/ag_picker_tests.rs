use super::*;
use crate::app_event::AppEvent;
use crate::rendered_selection::RegionAction;
use crate::rendered_selection::RenderedSelection;
use crate::terminal_palette::DefaultColors;
use crate::terminal_palette::StdoutColorLevel;
use crate::terminal_palette::with_test_palette_for_level;
use crate::tui::TuiEvent;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;
use ratatui::buffer::Cell as TerminalCell;
use ratatui::layout::Position;
use ratatui::style::Color;
use ratatui::style::Modifier;
use tokio::sync::mpsc::unbounded_channel;

#[test]
fn ag_picker_section_heading_is_outside_the_selectable_row() {
    let rows = [GenericDisplayRow {
        wrapped_name: vec![Line::from("This Chat").into(), Line::from("Team").into()],
        leading_lines: 1,
        ..Default::default()
    }];
    let state = ScrollState {
        selected_idx: Some(0),
        ..Default::default()
    };
    let area = Rect::new(0, 0, 20, 2);
    let mut buffer = Buffer::empty(area);
    let mut hit_areas = Vec::new();
    render_rows_inner(
        area,
        &mut buffer,
        &rows,
        &state,
        1,
        "No matches",
        ColumnWidthConfig::default(),
        Some(&mut hit_areas),
    );

    assert_eq!(buffer[(0, 0)].symbol(), "T");
    assert_eq!(buffer[(0, 1)].symbol(), "T");
    assert_eq!(hit_areas, [(Rect::new(0, 1, 20, 1), 0)]);
}

fn render_picker(view: &ListSelectionView, width: u16, height: u16) -> Buffer {
    let area = Rect::new(/*x*/ 3, /*y*/ 5, width, height);
    let mut buffer = Buffer::empty(area);
    view.render(area, &mut buffer);
    buffer
}

fn find_position(buffer: &Buffer, text: &str) -> Option<Position> {
    for y in buffer.area.y..buffer.area.bottom() {
        let mut line = String::new();
        let mut cells = Vec::new();
        for x in buffer.area.x..buffer.area.right() {
            let symbol = buffer[(x, y)].symbol();
            cells.extend(std::iter::repeat_n(x, symbol.len()));
            line.push_str(symbol);
        }
        if let Some(offset) = line.find(text) {
            return Some(Position::new(cells[offset], y));
        }
    }
    None
}

fn position_of(buffer: &Buffer, text: &str) -> Position {
    find_position(buffer, text).unwrap_or_else(|| panic!("Expected picker to render {text:?}"))
}

fn cell_at_text<'a>(buffer: &'a Buffer, text: &str) -> &'a TerminalCell {
    &buffer[position_of(buffer, text)]
}

fn click(view: &mut ListSelectionView, buffer: &Buffer, target: &str) {
    let position = position_of(buffer, target);
    let mut selection = RenderedSelection::default();
    selection.register(
        view.selectable_area()
            .expect("Picker results have a click area"),
        false,
    );
    let press = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: position.x,
        row: position.y,
        modifiers: KeyModifiers::NONE,
    };
    selection.handle_event(&TuiEvent::Mouse(press), buffer);
    let release = MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..press
    };
    let Some(RegionAction::Click(mouse)) =
        selection.handle_event(&TuiEvent::Mouse(release), buffer)
    else {
        panic!("A stationary click on the painted result must activate the picker");
    };
    view.handle_rendered_mouse(mouse);
}

#[test]
fn ag_delegation_actions_share_a_row_and_select_independently() {
    use codex_settings::subagent as ui;

    for (width, key, cancel) in [
        (90, Some(KeyCode::Right), true),
        (90, Some(KeyCode::Left), false),
        (90, None, true),
        (90, None, false),
        (29, None, true),
    ] {
        let (sender, mut events) = unbounded_channel();
        let menu = ui::menu(
            "delegation-panel",
            "Delegation",
            vec![
                ui::item("Team", ui::Action::PanelTeam),
                ui::item("Enter Delegation Mode", ui::Action::PanelActivate),
            ],
            0,
            ui::Action::PanelCancel,
        );
        let mut view = ListSelectionView::new(
            crate::config_panel::fork::delegation_view(menu),
            AppEventSender::new(sender),
            crate::keymap::RuntimeKeymap::default_list(),
        );
        let buffer = render_picker(&view, width, view.desired_height(width));
        assert!(find_position(&buffer, "1. Team").is_none());
        let primary = position_of(&buffer, "Enter Delegation Mode");
        let secondary = position_of(&buffer, "Exit");
        assert_eq!(primary.y, position_of(&buffer, "Team").y + 2);
        if width == 90 {
            assert_eq!(primary.y, secondary.y);
            assert!(primary.x < secondary.x);
        } else {
            assert!(secondary.y > primary.y);
        }
        assert!(buffer[primary].modifier.contains(Modifier::BOLD));
        assert!(!buffer[secondary].modifier.contains(Modifier::BOLD));
        if let Some(key) = key {
            view.handle_key_event(KeyCode::Down.into());
            view.handle_key_event(KeyCode::Right.into());
            view.handle_key_event(key.into());
            view.handle_key_event(KeyCode::Enter.into());
        } else {
            click(
                &mut view,
                &buffer,
                if cancel {
                    "Exit"
                } else {
                    "Enter Delegation Mode"
                },
            );
        }
        let Ok(AppEvent::ForkSetting(codex_settings::Event::Delegation(action))) =
            events.try_recv()
        else {
            panic!("expected an action");
        };
        assert!(matches!(
            (*action, cancel),
            (ui::Action::PanelCancel, true) | (ui::Action::PanelActivate, false)
        ));
        assert!(events.try_recv().is_err());
    }
}

#[test]
fn ag_checkbox_picker_supports_enter_space_and_click() {
    let (sender, mut events) = unbounded_channel();
    let keymap = crate::keymap::RuntimeKeymap::default_list();
    let mut view = ListSelectionView::new(
        SelectionViewParams {
            fork_style: true,
            view_id: Some("delegation-tools"),
            title: Some("Allowed Tools".into()),
            footer_hint: Some(crate::bottom_pane::popup_consts::checkbox_picker_hint_line(
                &keymap,
            )),
            items: vec![
                SelectionItem {
                    name: "Allow coding tools".into(),
                    checkbox_toggle: true,
                    toggle: Some(SelectionToggle {
                        is_on: false,
                        action: Box::new(|enabled, tx| {
                            tx.send(AppEvent::UpdateModel(enabled.to_string()));
                        }),
                    }),
                    ..Default::default()
                },
                SelectionItem::back(),
            ],
            ..SelectionViewParams::picker()
        },
        AppEventSender::new(sender),
        keymap,
    );
    let wide = render_picker(&view, /*width*/ 48, view.desired_height(48));
    position_of(&wide, "enter/space toggle");
    view.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(events.try_recv(), Ok(AppEvent::UpdateModel(value)) if value == "true"));
    view.handle_key_event(KeyCode::Char(' ').into());
    assert!(matches!(events.try_recv(), Ok(AppEvent::UpdateModel(value)) if value == "false"));

    let before = render_picker(&view, /*width*/ 18, /*height*/ 14);
    assert!(position_of(&before, "coding").y > position_of(&before, "[ ]").y);
    click(&mut view, &before, "coding");
    assert!(matches!(events.try_recv(), Ok(AppEvent::UpdateModel(value)) if value == "true"));
    assert!(!view.is_complete());

    let after = render_picker(&view, /*width*/ 18, /*height*/ 14);
    position_of(&after, "[x]");
    click(&mut view, &after, "Back");
    assert_eq!(view.completion(), Some(ViewCompletion::Cancelled));
    assert!(events.try_recv().is_err());
}

#[test]
fn ag_picker_separates_visible_groups_without_selectable_gaps() {
    for row_display in [
        SelectionRowDisplay::Wrapped,
        SelectionRowDisplay::SingleLine,
    ] {
        let (sender, _events) = unbounded_channel();
        let item = |name: &str| SelectionItem {
            name: name.to_owned(),
            search_value: Some(name.to_owned()),
            ..Default::default()
        };
        let mut view = ListSelectionView::new(
            SelectionViewParams {
                row_display,
                fork_style: true,
                is_searchable: true,
                items: SelectionItem::grouped([
                    vec![item("View tools"), item("View settings")],
                    vec![],
                    vec![item("Connect"), item("Edit settings")],
                    vec![SelectionItem::back()],
                ]),
                ..SelectionViewParams::picker()
            },
            AppEventSender::new(sender),
            crate::keymap::RuntimeKeymap::default_list(),
        );
        let buffer = render_picker(&view, 40, view.desired_height(40));
        let first = position_of(&buffer, "View tools").y;
        assert_eq!(position_of(&buffer, "View settings").y, first + 1);
        assert_eq!(position_of(&buffer, "Connect").y, first + 3);
        assert_eq!(position_of(&buffer, "Back").y, first + 6);

        view.set_search_query("settings".into());
        let filtered = render_picker(&view, 40, view.desired_height(40));
        let top = position_of(&filtered, "View settings").y;
        assert_eq!(position_of(&filtered, "Edit settings").y, top + 2);
        view.handle_rendered_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            row: top + 1,
            column: position_of(&filtered, "Edit settings").x,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(view.selected_actual_idx(), Some(1));
        view.handle_key_event(KeyCode::Down.into());
        assert_eq!(view.selected_actual_idx(), Some(3));
        let short = render_picker(&view, 40, 4);
        assert!(find_position(&short, "View settings").is_none());
        assert_eq!(position_of(&short, "› Edit settings").y, short.area.y + 2);
    }
}

#[test]
fn ag_short_picker_hides_back_when_its_separator_cannot_fit() {
    for row_display in [
        SelectionRowDisplay::Wrapped,
        SelectionRowDisplay::SingleLine,
    ] {
        let (sender, _events) = unbounded_channel();
        let mut view = ListSelectionView::new(
            SelectionViewParams {
                row_display,
                items: vec![
                    SelectionItem {
                        name: "Coding Team".into(),
                        ..Default::default()
                    },
                    SelectionItem::back(),
                ],
                ..SelectionViewParams::picker()
            },
            AppEventSender::new(sender),
            crate::keymap::RuntimeKeymap::default_list(),
        );
        let clipped = render_picker(&view, /*width*/ 24, /*height*/ 2);
        position_of(&clipped, "Coding Team");
        assert!(find_position(&clipped, "Back").is_none());
        assert_eq!(view.rendered_item_count(), 1);

        view.handle_key_event(KeyCode::Down.into());
        let scrolled = render_picker(&view, /*width*/ 24, /*height*/ 2);
        assert!(find_position(&scrolled, "Coding Team").is_none());
        assert_eq!(
            position_of(&scrolled, "›").y,
            position_of(&scrolled, "Back").y
        );
        assert!(
            !cell_at_text(&scrolled, "Back")
                .modifier
                .intersects(Modifier::BOLD | Modifier::DIM)
        );
        click(&mut view, &scrolled, "Back");
        assert_eq!(view.completion(), Some(ViewCompletion::Cancelled));
    }
}

#[test]
fn ag_short_picker_click_activates_the_back_row_after_wrapped_items_scroll() {
    let (sender, _events) = unbounded_channel();
    let mut view = ListSelectionView::new(
        SelectionViewParams {
            fork_style: true,
            title: Some("Allowed Tools".into()),
            initial_selected_idx: Some(3),
            items: [
                "Allow a very long tool with a name that wraps",
                "Allow another tool with a long and wrapped name",
                "Allow the last tool with a long and wrapped name",
            ]
            .into_iter()
            .map(|name| SelectionItem {
                name: name.into(),
                ..Default::default()
            })
            .chain([SelectionItem::back()])
            .collect(),
            ..SelectionViewParams::picker()
        },
        AppEventSender::new(sender),
        crate::keymap::RuntimeKeymap::default_list(),
    );
    let buffer = render_picker(&view, /*width*/ 18, /*height*/ 5);
    assert!(view.rendered_item_count() < view.items.len());
    click(&mut view, &buffer, "Back");
    assert_eq!(view.completion(), Some(ViewCompletion::Cancelled));
}

#[test]
fn ag_back_uses_an_unnumbered_row_with_a_blank_line_above_it() {
    let (sender, _events) = unbounded_channel();
    let mut view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Choose a team".into()),
            items: vec![
                SelectionItem {
                    name: "Coding Team".into(),
                    ..Default::default()
                },
                SelectionItem {
                    name: "Done".into(),
                    ..Default::default()
                },
                SelectionItem::back(),
            ],
            ..SelectionViewParams::picker()
        },
        AppEventSender::new(sender),
        crate::keymap::RuntimeKeymap::default_list(),
    );
    let buffer = render_picker(&view, /*width*/ 32, view.desired_height(32));
    let done = position_of(&buffer, "2. Done");
    let back = position_of(&buffer, "Back");
    assert_eq!(back.y, done.y + 2);
    assert_eq!(back.x, done.x + 3);
    for x in buffer.area.x..buffer.area.right() {
        assert_eq!(buffer[(x, back.y - 1)].symbol(), " ");
    }
    view.handle_key_event(KeyCode::Char('3').into());
    assert!(!view.is_complete());
    click(&mut view, &buffer, "Back");
    assert_eq!(view.completion(), Some(ViewCompletion::Cancelled));
}

#[test]
fn ag_picker_active_tab_tracks_the_terminal_tint() {
    let fill = |bg| {
        with_test_palette_for_level(
            Some(DefaultColors {
                fg: Some((235, 235, 235)),
                bg,
            }),
            StdoutColorLevel::TrueColor,
            || crate::bottom_pane::active_tab_style().bg,
        )
    };
    assert_ne!(fill((15, 20, 50)), fill((50, 20, 15)));
}

#[test]
fn ag_picker_search_uses_the_field_palette_for_label_query_and_placeholder() {
    for (fg, bg) in [
        ((32, 32, 32), (255, 255, 255)),
        ((230, 230, 230), (18, 20, 30)),
    ] {
        for level in [
            StdoutColorLevel::TrueColor,
            StdoutColorLevel::Ansi256,
            StdoutColorLevel::Ansi16,
            StdoutColorLevel::Unknown,
        ] {
            with_test_palette_for_level(Some(DefaultColors { fg: Some(fg), bg }), level, || {
                let (sender, _events) = unbounded_channel();
                let mut view = ListSelectionView::new(
                    SelectionViewParams {
                        is_searchable: true,
                        search_mode: SearchMode::OnDemand(crate::key_hint::plain(KeyCode::Char(
                            '/',
                        ))),
                        search_placeholder: Some("Filter servers".into()),
                        ..SelectionViewParams::picker()
                    },
                    AppEventSender::new(sender),
                    crate::keymap::RuntimeKeymap::default_list(),
                );
                view.handle_key_event(KeyCode::Char('/').into());
                let empty = render_picker(&view, 48, view.desired_height(48));
                let placeholder = cell_at_text(&empty, "Filter servers");
                assert!(placeholder.modifier.contains(Modifier::ITALIC));
                view.handle_key_event(KeyCode::Char('x').into());
                let buffer = render_picker(&view, 48, view.desired_height(48));
                let label = cell_at_text(&buffer, "Search › x");
                let query = cell_at_text(&buffer, "x");
                assert_eq!(label.bg, query.bg);
                assert_eq!(label.fg, placeholder.fg);
                assert!(!label.modifier.intersects(Modifier::BOLD | Modifier::DIM));
                assert!(query.modifier.contains(Modifier::BOLD));
                assert_eq!(
                    query.fg,
                    crate::style::readable_color_on(Color::Reset, Some(query.bg))
                );
                if matches!(
                    level,
                    StdoutColorLevel::TrueColor | StdoutColorLevel::Ansi256
                ) {
                    assert_ne!(label.fg, query.fg);
                    assert_eq!(
                        label.fg,
                        crate::style::secondary_text_style_on(Color::Reset, Some(label.bg))
                            .fg
                            .unwrap()
                    );
                } else {
                    assert_eq!(label.fg, Color::Reset);
                    assert!(label.modifier.contains(Modifier::UNDERLINED));
                }
            });
        }
    }
}

#[test]
fn ag_delegation_picker_preserves_roles_in_light_dark_and_ansi_palettes() {
    for (fg, bg) in [
        ((32, 32, 32), (255, 255, 255)),
        ((230, 230, 230), (18, 20, 30)),
    ] {
        for level in [
            StdoutColorLevel::TrueColor,
            StdoutColorLevel::Ansi256,
            StdoutColorLevel::Ansi16,
            StdoutColorLevel::Unknown,
        ] {
            with_test_palette_for_level(Some(DefaultColors { fg: Some(fg), bg }), level, || {
                let (sender, _events) = unbounded_channel();
                let keymap = crate::keymap::RuntimeKeymap::default_list();
                let params = delegation::delegation_columns(
                    SelectionViewParams {
                        title: Some("Delegation".into()),
                        subtitle: Some("Configure the coordinator.".into()),
                        footer_note: Some("Applies to new sessions.".into()),
                        footer_hint: Some(
                            crate::bottom_pane::popup_consts::picker_hint_line_for_keymap(&keymap),
                        ),
                        initial_selected_idx: Some(0),
                        items: vec![
                            SelectionItem {
                                name: "Agent Access".into(),
                                category_tag: Some("Execution".into()),
                                description: Some("Manage allowed tools.".into()),
                                ..Default::default()
                            },
                            SelectionItem {
                                name: "Coding Team".into(),
                                is_current: true,
                                delegation_group: Some(Box::new(delegation::Group {
                                    starts_group: true,
                                    secondary_action: None,
                                    section: Some("Saved Teams".into()),
                                    details: vec![(
                                        "Coordinator".into(),
                                        "Gateway / Atlas (High)".into(),
                                        "Assign coding tasks.".into(),
                                    )],
                                })),
                                ..Default::default()
                            },
                            SelectionItem {
                                name: "Global Default".into(),
                                category_tag: Some("Choose a Team".into()),
                                ..Default::default()
                            },
                        ],
                        ..SelectionViewParams::picker()
                    },
                    Some(("Setting", "Value", "Explanation")),
                );
                let view = ListSelectionView::new(params, AppEventSender::new(sender), keymap);
                let buffer = render_picker(&view, /*width*/ 96, view.desired_height(96));
                let value = cell_at_text(&buffer, "Execution");
                let help = cell_at_text(&buffer, "Manage allowed tools.");
                let model = cell_at_text(&buffer, "Gateway / Atlas");
                let effort = cell_at_text(&buffer, "(High)");
                let heading = cell_at_text(&buffer, "Explanation");
                let subtitle = cell_at_text(&buffer, "Configure the coordinator.");
                let note = cell_at_text(&buffer, "Applies to new sessions.");
                assert!(value.modifier.contains(Modifier::BOLD));
                assert!(model.modifier.contains(Modifier::BOLD));
                assert!(heading.modifier.contains(Modifier::BOLD));
                assert_eq!(heading.fg, subtitle.fg);
                assert!(
                    cell_at_text(&buffer, "Choose a Team")
                        .modifier
                        .contains(Modifier::ITALIC)
                );
                assert!(
                    cell_at_text(&buffer, "enter")
                        .modifier
                        .contains(Modifier::BOLD)
                );
                assert_eq!(value.bg, help.bg);
                assert_eq!(
                    position_of(&buffer, "›").y,
                    position_of(&buffer, "Execution").y
                );
                assert_eq!(
                    position_of(&buffer, "✓ (current)").y,
                    position_of(&buffer, "Coding Team").y,
                );
                for cell in [help, effort, subtitle, note] {
                    assert!(!cell.modifier.intersects(Modifier::BOLD | Modifier::DIM));
                }
                if matches!(
                    level,
                    StdoutColorLevel::TrueColor | StdoutColorLevel::Ansi256
                ) {
                    assert_ne!(value.fg, help.fg);
                    assert_ne!(model.fg, effort.fg);
                    for cell in [value, help, model, effort, heading, subtitle, note] {
                        assert_eq!(
                            cell.fg,
                            crate::style::readable_color_on(cell.fg, Some(cell.bg))
                        );
                    }
                } else {
                    assert!(value.modifier.contains(Modifier::REVERSED));
                    assert!(help.modifier.contains(Modifier::REVERSED));
                    assert!(!model.modifier.contains(Modifier::REVERSED));
                    assert_eq!(value.fg, Color::Reset);
                }
            });
        }
    }
}
