use super::*;
use crate::app::owned_transcript::tests::attach_thread;
use crate::app::owned_transcript::tests::mouse;
use crate::app::owned_transcript::tests::user_cell;
use crate::app::test_support::enable_side_retention;
use crate::app::test_support::make_test_app;
use crate::app::test_support::side_frame;
use crate::history_cell::HistoryCell;
use crate::history_cell::new_user_prompt;
use crate::task_mentions::targets::Targets;
use codex_protocol::user_input::TextElement;
use ratatui::layout::Size;

#[test]
fn ag_mention_preview_preserves_selected_targets_across_wrapping() {
    let first = format!("thread://{}", ThreadId::new());
    let second = format!("thread://cloud/{}", ThreadId::new());
    let mut text = String::from("界 @rename ");
    let mut elements = Vec::new();
    for path in [&first, &second] {
        let start = text.len();
        text.push_str(&format!("[@rename another chat]({path})"));
        elements.push(TextElement::new(
            (start..text.len()).into(),
            Some("@rename another chat".into()),
        ));
        text.push(' ');
    }
    let mut targets = Targets::default();
    let (message, elements) =
        crate::task_mentions::decode_targets(&text, elements, &Default::default(), &mut targets);
    let cell = new_user_prompt(message, elements, vec![], vec![]).with_targets(targets);
    for width in [16, 120] {
        let links = cell
            .transcript_hyperlink_lines(width)
            .into_iter()
            .flat_map(|l| l.hyperlinks)
            .collect::<Vec<_>>();
        assert!(links.iter().all(|l| l.terminal_destination().is_none()));
        let mut paths = links
            .iter()
            .filter_map(|l| l.interaction_destination())
            .collect::<Vec<_>>();
        if width == 16 {
            assert!(paths.len() > 2);
        }
        paths.dedup();
        assert_eq!(paths, [first.clone(), second.clone()]);
    }
}

#[tokio::test]
async fn ag_mention_preview_keeps_main_chat_and_restores_sidebar() -> Result<()> {
    let mut app = make_test_app().await;
    let original = ThreadId::new();
    attach_thread(&mut app, original);
    enable_side_retention(&mut app)?;
    app.local_settings.tui.animations = false;
    app.chat_widget.apply_external_edit("Unsent draft".into());
    app.keymap.app.select_transcript = vec![crate::key_hint::plain(KeyCode::F(8))];
    let size = Size::new(180, 24);
    let mut tui = crate::tui::test_support::make_test_tui_with_size(size)?;
    tui.set_owned_screen(true)?;
    let id = ThreadId::new();
    let path = format!("thread://{id}");
    let text = "@rename is 282 right?";
    let elements = vec![TextElement::new((0..7).into(), Some("@rename".into()))];
    let targets = Targets::from_draft(
        text,
        &elements,
        &[crate::bottom_pane::MentionBinding {
            sigil: '@',
            mention: "rename".into(),
            path,
        }],
    );
    app.thread_views
        .current_mut()
        .transcript_cells
        .push(Arc::new(
            new_user_prompt(text.into(), elements, vec![], vec![]).with_targets(targets),
        ));
    app.sidebar_mut()
        .show(SidebarContent::Chooser, PaneFocus::Main);
    let screen = side_frame(&mut app, &mut tui, size)?;
    let (row, column) = screen
        .lines()
        .enumerate()
        .find_map(|(r, line)| {
            line.find("@rename").map(|i| {
                (
                    r as u16,
                    unicode_width::UnicodeWidthStr::width(&line[..i]) as u16,
                )
            })
        })
        .expect("visible mention");
    assert_eq!(
        app.transcript_view.link_at(column, row),
        Some(format!("thread://{id}"))
    );
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        let TuiEvent::Mouse(event) = mouse(kind, column, row) else {
            unreachable!()
        };
        let view = app.thread_views.current_mut();
        if let Some(crate::transcript_view::ViewAction::OpenLink(url)) = view
            .transcript_view
            .handle_mouse(event, &view.transcript_cells)
        {
            app.open_url_in_browser(url);
        }
    }
    let preview = app
        .sidebar_mut()
        .preview_mut()
        .expect("click opens transcript");
    assert_eq!(preview.id, id);
    preview.title = "rename".into();
    preview.model = Some("preview-model".into());
    preview.replace((0..40).map(|n| user_cell(&format!("Update {n}"))).collect());
    let screen = side_frame(&mut app, &mut tui, size)?;
    assert!(
        screen.lines().next().unwrap().contains("rename"),
        "{screen}"
    );
    assert!(screen.contains("Update 39"), "{screen}");
    let status = screen.lines().last().unwrap();
    let (_, sidebar) = status.split_once('│').unwrap();
    assert!(sidebar.starts_with("preview-model  "), "{screen}");
    assert!(screen.contains("esc close · Watch only"), "{screen}");
    assert!(screen.contains("find"), "{screen}");
    assert!(screen.contains("select"), "{screen}");
    assert!(app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::F(3).into())));
    assert!(side_frame(&mut app, &mut tui, size)?.contains("Find:"));
    assert!(app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::Esc.into())));
    assert!(app.sidebar_mut().preview_mut().is_some());
    assert!(app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::F(8).into())));
    assert!(app.focused_transcript().is_select_mode());
    assert!(!app.transcript_view.is_select_mode());
    assert!(app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::Esc.into())));
    assert!(!app.focused_transcript().is_select_mode());
    assert_eq!(app.chat_widget.composer_text_with_pending(), "Unsent draft");
    assert!(app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::Char('k').into())));
    app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::PageUp.into()));
    let earlier = side_frame(&mut app, &mut tui, size)?;
    assert!(!earlier.contains("Update 39"), "{earlier}");
    app.sidebar_mut()
        .preview_mut()
        .unwrap()
        .replace(vec![user_cell("Ticket 282")]);
    let refreshed = side_frame(&mut app, &mut tui, size)?;
    // The footer can switch to the latest-reply shortcut while the visible messages stay put.
    let messages = |screen: &str| {
        screen
            .lines()
            .filter(|line| line.contains("Update "))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(!messages(&earlier).is_empty());
    assert_eq!(messages(&earlier), messages(&refreshed));
    app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::End.into()));
    app.sidebar_mut()
        .preview_mut()
        .unwrap()
        .replace(vec![user_cell("Ticket 282")]);
    let screen = side_frame(&mut app, &mut tui, size)?;
    assert!(
        screen.contains("Ticket 282") && screen.contains("Open chat") && screen.contains("@rename"),
        "{screen}"
    );
    assert_eq!(app.current_displayed_thread_id(), Some(original));
    let screen = side_frame(&mut app, &mut tui, Size::new(80, 24))?;
    assert!(
        screen.contains("Ticket 282") && !screen.contains("@rename"),
        "{screen}"
    );
    assert!(app.mention_preview_input(&mut tui, &TuiEvent::Key(KeyCode::Esc.into())));
    assert!(matches!(
        app.sidebar().and_then(|s| s.visible_content()),
        Some(SidebarContent::Chooser)
    ));
    Ok(())
}
