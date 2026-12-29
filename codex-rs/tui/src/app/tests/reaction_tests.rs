use super::*;
use crate::app::view_history::HistoryOutput;
use crate::thread_transcript::RawReasoningVisibility;
use crate::thread_transcript::thread_items_to_transcript_cells;
use codex_app_server_protocol::FunctionCallOutputKind;
use codex_app_server_protocol::ItemCompletedNotification;
use codex_protocol::models::FunctionCallOutputBody;
use codex_protocol::reaction;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use pretty_assertions::assert_eq;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const MESSAGE: &str = "Does this look right?";
const EMOJI: &str = "👍";

fn prompt(id: &str) -> ThreadItemPayload {
    ThreadItemPayload::UserMessage {
        id: format!("item-{id}"),
        client_id: Some(id.to_owned()),
        content: vec![UserInput::Text {
            text: MESSAGE.to_owned(),
            text_elements: Vec::new(),
        }],
    }
}

fn reaction_item(id: &str) -> ThreadItemPayload {
    let reaction = reaction::Reaction {
        client_id: id.to_owned(),
        emoji: EMOJI.to_owned(),
    };
    ThreadItemPayload::FunctionCallOutput {
        id: format!("{}call", reaction::ITEM_PREFIX),
        name: reaction::TOOL_NAME.to_owned(),
        namespace: Some(reaction::NAMESPACE.to_owned()),
        kind: Some(FunctionCallOutputKind::ToolResult),
        is_steer: false,
        output: FunctionCallOutputBody::Text(serde_json::to_string(&reaction).unwrap()),
    }
}

#[test]
fn ag_replayed_reaction_uses_the_bottom_edge_after_wrapping_and_resize() {
    let cells = thread_items_to_transcript_cells(
        None,
        std::path::Path::new("."),
        [
            prompt("first"),
            prompt("last"),
            reaction_item("last"),
            reaction_item("last"),
        ],
        RawReasoningVisibility::Hidden,
        None,
    );
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[1].raw_lines()[0].to_string(), MESSAGE);
    let mut view = crate::transcript_view::TranscriptView::default();
    for width in [60, 14, 42] {
        let area = Rect::new(0, 0, width, 24);
        let mut buffer = Buffer::empty(area);
        let colors = crate::terminal_probe::DefaultColors {
            fg: (224, 224, 224),
            bg: (20, 20, 20),
        };
        crate::terminal_palette::with_test_default_colors(Some(colors), || {
            view.render(area, &mut buffer, &cells);
        });
        let rows: Vec<_> = (0..area.height)
            .filter(|&y| (0..width).any(|x| buffer[(x, y)].symbol() == EMOJI))
            .collect();
        assert_eq!(rows.len(), 1, "{buffer:?}");
        let bottom = rows[0];
        assert_eq!(buffer[(width - 5, bottom)].symbol(), EMOJI, "{buffer:?}");
        let fill = buffer[(0, bottom - 1)].bg;
        for x in 0..width {
            let cell = &buffer[(x, bottom)];
            assert_eq!(cell.bg, ratatui::style::Color::Reset);
            if !(width - 5..width - 3).contains(&x) {
                assert_eq!(cell.symbol(), "▀");
                assert_eq!(cell.fg, fill);
            }
        }
        assert!(
            (0..width).any(|x| buffer[(x, bottom - 1)].symbol() == "?"),
            "{buffer:?}"
        );
    }
    for width in 0..5 {
        let rows = cells[1].display_lines(width);
        assert!(!rows.last().unwrap().to_string().contains(EMOJI));
    }
}

#[tokio::test]
async fn ag_live_reaction_updates_only_the_submitting_chat_once() {
    let (mut app, mut events, mut ops) = make_test_app_with_channels().await;
    let id = ThreadId::new();
    app.configure_test_thread_quiet(id);
    while events.try_recv().is_ok() {}
    app.chat_widget.apply_external_edit(MESSAGE.to_owned());
    app.chat_widget
        .handle_key_event(KeyEvent::from(KeyCode::Enter));
    let Op::UserTurn {
        client_user_message_id,
        ..
    } = next_user_turn_op(&mut ops)
    else {
        panic!("expected user turn");
    };
    let mut output = HistoryOutput::default();
    let view = app.thread_views.current_mut();
    while let Ok(event) = events.try_recv() {
        if let AppEvent::InsertHistoryCell(cell) = event {
            view.insert_history_cell(&mut output, cell);
        }
    }
    let mut other = make_test_app().await;
    other.transcript_cells.clone_from(&view.transcript_cells);
    assert_eq!(other.transcript_cells.len(), 1);
    let mut updated = None;
    for _ in 0..2 {
        view.chat_widget.handle_server_notification(
            ServerNotification::ItemCompleted(ItemCompletedNotification::new(
                id.to_string(),
                "turn".into(),
                reaction_item(&client_user_message_id),
                None,
                1,
            )),
            None,
        );
        while let Ok(event) = events.try_recv() {
            match event {
                AppEvent::ReactToPrompt(_) => {
                    view.apply_stream_event(&mut output, event, std::path::Path::new("."));
                }
                AppEvent::InsertHistoryCell(_) => panic!("unexpected reply or tool row"),
                _ => {}
            }
        }
        assert_eq!(view.transcript_cells.len(), 1);
        let cell = &view.transcript_cells[0];
        assert!(
            cell.display_lines(40)
                .last()
                .unwrap()
                .to_string()
                .contains(EMOJI)
        );
        if let Some(previous) = &updated {
            assert!(Arc::ptr_eq(previous, cell));
        }
        updated = Some(Arc::clone(cell));
    }
    assert!(
        !other.transcript_cells[0]
            .display_lines(40)
            .last()
            .unwrap()
            .to_string()
            .contains(EMOJI)
    );
}

#[test]
fn ag_older_prompt_page_restores_a_previously_loaded_reaction() {
    let mut page = thread_items_to_transcript_cells(
        None,
        std::path::Path::new("."),
        [prompt("sent")],
        RawReasoningVisibility::Hidden,
        None,
    );
    let turn = test_turn(
        "turn",
        TurnStatus::Completed,
        vec![prompt("sent"), reaction_item("sent")],
    );
    crate::app::thread_views::ThreadView::restore_page_reactions(&mut page, &[turn]);
    assert!(
        page[0]
            .display_lines(40)
            .last()
            .unwrap()
            .to_string()
            .contains(EMOJI)
    );
}

#[test]
fn ag_unrelated_tool_outputs_cannot_react_to_prompts() {
    let mut untrusted = reaction_item("sent");
    if let ThreadItemPayload::FunctionCallOutput { id, .. } = &mut untrusted {
        *id = "plain-tool-result".into();
    }
    let cells = thread_items_to_transcript_cells(
        None,
        std::path::Path::new("."),
        [prompt("sent"), untrusted, reaction_item("different")],
        RawReasoningVisibility::Hidden,
        None,
    );
    assert_eq!(cells.len(), 1);
    assert!(
        !cells[0]
            .display_lines(40)
            .last()
            .unwrap()
            .to_string()
            .contains(EMOJI)
    );
}
