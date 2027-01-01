use super::Reactions;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

#[test]
fn ag_reaction_crosses_the_original_edge_without_repainting_it() {
    let mut reactions = Reactions::default();
    for (fill, background) in [
        (Color::Rgb(56, 52, 50), Color::Black),
        (Color::Rgb(216, 216, 216), Color::White),
    ] {
        for width in [14, 60] {
            let area = Rect::new(3, 4, width, 2);
            let row = Rect::new(area.x, area.y, width, 1);
            let mut buffer = Buffer::empty(area);
            for x in area.x..area.right() {
                buffer[(x, area.y)].set_bg(fill);
                buffer[(x, area.y + 1)].set_bg(background);
            }
            for emoji in ["👍", "🎉", "👩‍💻"] {
                reactions.clear_placements();
                assert!(reactions.place(emoji, row, area.bottom(), (14, 32), &buffer));
                let placements = reactions.placements().collect::<Vec<_>>();
                let [placement] = placements.as_slice() else {
                    panic!("expected one reaction image");
                };
                let pixels = &placement.image.pixels;
                let mut ink = pixels
                    .enumerate_rows()
                    .filter_map(|(y, mut row)| row.any(|(_, _, pixel)| pixel[3] > 0).then_some(y));
                let first = ink.next().unwrap();
                let last = ink.last().unwrap();
                assert!(first < 32 && last >= 32);
                assert!((first + last + 1).abs_diff(64) <= 1);
                assert_eq!(placement.area.y, area.y);
                assert_eq!(placement.area.right(), area.right() - 2);
            }
            reactions.clear_placements();
            assert!(!reactions.place("👍", row, row.bottom(), (14, 32), &buffer));
            buffer[(area.right() - 4, area.y + 1)].set_symbol("x");
            assert!(!reactions.place("👍", row, area.bottom(), (14, 32), &buffer));
            assert_eq!(reactions.placements().count(), 0);
        }
    }
}

#[test]
fn ag_conversation_redraw_drops_previous_reaction_placements() {
    use crate::transcript_view::RenderContent;
    use crate::transcript_view::TranscriptView;

    let area = Rect::new(0, 0, 20, 6);
    let row = Rect::new(0, 0, area.width, 1);
    let mut buffer = Buffer::empty(area);
    for x in 0..row.width {
        buffer[(x, row.y)].set_bg(Color::DarkGray);
    }
    let mut view = TranscriptView::default();
    assert!(
        view.reaction_images
            .place("👍", row, area.bottom(), (14, 32), &buffer)
    );
    assert_eq!(view.image_placements().len(), 1);

    view.paint_rows(area, &mut buffer, &[], RenderContent::Conversation(0));

    assert!(view.image_placements().is_empty());
}
