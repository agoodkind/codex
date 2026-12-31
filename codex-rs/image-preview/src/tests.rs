use super::Action;
use super::Attachment;
use super::Effect;
use super::Event;
use super::Hit;
use super::Lightbox;
use super::Owner;
use super::Viewer;
use crossterm::event::KeyModifiers;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;
use ratatui::layout::Rect;

#[test]
fn ag_lightbox_keeps_compact_controls_separate_from_the_photo() {
    for draft in [false, true] {
        for width in [4, 26, 27] {
            let viewport = Rect::new(3, 2, width, 10);
            let layout = Lightbox::new(viewport, draft);
            let buttons = layout.buttons().collect::<Vec<_>>();
            assert_eq!(buttons.len(), if draft { 3 } else { 2 });
            for (rect, _, _) in &buttons {
                assert_eq!(rect.intersection(viewport), *rect);
                assert!(!rect.intersects(layout.image));
            }
            let [
                (left, close, Action::Toggle),
                (right, open, Action::External),
                ..,
            ] = buttons.as_slice()
            else {
                panic!("expected close and open controls");
            };
            assert!(left.right() <= right.left());
            let expected = if width < 27 {
                ("←", "→")
            } else {
                ("← Close", "Open externally →")
            };
            assert_eq!((*close, *open), expected);
            if draft {
                assert_eq!(
                    buttons[2].1,
                    if width < 10 {
                        "🗑\u{fe0e}"
                    } else {
                        "🗑\u{fe0e} Remove"
                    }
                );
            }
        }
    }
}

#[test]
fn ag_release_over_another_attachment_does_not_expand_it() {
    let hit = |data: &'static str| Hit {
        owner: Some(Owner {
            cell: Some(0),
            slot: 0,
        }),
        area: Rect::new(0, 0, 6, 3),
        hover: Rect::new(0, 0, 6, 3),
        attachment: Attachment::Data(data.into()),
        action: Action::Toggle,
    };
    let mouse = |kind| {
        Event::Mouse(MouseEvent {
            kind,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::empty(),
        })
    };
    let mut viewer = Viewer::default();
    let down = mouse(MouseEventKind::Down(MouseButton::Left));
    let up = mouse(MouseEventKind::Up(MouseButton::Left));
    assert!(matches!(
        viewer.input(down, Some(hit("one"))),
        Effect::Consumed
    ));
    assert!(matches!(
        viewer.input(up, Some(hit("two"))),
        Effect::Consumed
    ));
    assert!(viewer.selected_image().is_none());
}
