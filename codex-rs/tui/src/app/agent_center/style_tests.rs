use super::*;
use crate::bottom_pane::picker_style::ForkPickerStyles;
use crate::terminal_palette::DefaultColors;
use crate::terminal_palette::StdoutColorLevel;
use crate::terminal_palette::with_test_palette_for_level;
use pretty_assertions::assert_eq;
use ratatui::buffer::Buffer;
use ratatui::style::Modifier;

#[tokio::test]
async fn ag_agent_center_search_and_rename_use_the_picker_palette() {
    let app = make_test_app().await;
    let area = Rect::new(0, 0, 76, 16);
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
                let mut view = app.agents_overview_view(
                    vec![overview_thread(
                        ThreadId::new(),
                        None,
                        "Review",
                        ThreadStatus::Idle,
                    )],
                    None,
                );
                let field = crate::bottom_pane::active_tab_style();
                let styles = ForkPickerStyles::new(field.bg, None);
                for (key, prompt) in [('r', "Rename › Review"), ('/', "Search › Review")] {
                    view.handle_key_event(KeyCode::Char(key).into());
                    if key == '/' {
                        view.handle_paste("Review".into());
                    }
                    let mut buffer = Buffer::empty(area);
                    view.render(area, &mut buffer);
                    let y = painted_row(&screen(&view, area.width, area.height), prompt);
                    let label = &buffer[(2, y)];
                    let value = &buffer[(11, y)];
                    assert_eq!(Some(label.bg), field.bg);
                    assert_eq!(Some(label.fg), styles.secondary.fg);
                    assert_eq!(Some(value.fg), styles.label.fg);
                    assert!(!label.modifier.intersects(Modifier::BOLD | Modifier::DIM));
                    assert!(value.modifier.contains(Modifier::BOLD));
                    assert_eq!(view.cursor_pos(area), Some((17, y)));
                    view.handle_key_event(KeyCode::Esc.into());
                }
            });
        }
    }
}
