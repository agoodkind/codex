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
        for width in [4, 26, 27, 100] {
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
            assert_eq!(left.y, viewport.y);
            assert_eq!(right.y, viewport.y);
            assert_eq!(left.x, viewport.x + 1);
            assert_eq!(right.right(), viewport.right() - 1);
            if draft {
                assert_eq!(buttons[2].0.y, viewport.bottom() - 1);
                assert_eq!(buttons[2].0.x, left.x);
            }
            if width == 100 {
                assert_eq!(*close, "[← Close (Esc)]");
                assert_eq!(*open, "[Open externally (O) →]");
                if draft {
                    assert_eq!(buttons[2].1, "[X Remove (Del)]");
                }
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
    assert!(viewer.expanded_images().next().is_none());
}

#[test]
fn ag_each_occurrence_expands_and_collapses_independently() {
    let hit = |slot| Hit {
        owner: Some(Owner {
            cell: Some(0),
            slot,
        }),
        area: Rect::new(0, 0, 6, 3),
        hover: Rect::new(0, 0, 6, 3),
        attachment: Attachment::Data("shared".into()),
        action: Action::Toggle,
    };
    let mut viewer = Viewer::default();
    for (slot, expected) in [(0, vec![0]), (1, vec![0, 1]), (0, vec![1]), (1, vec![])] {
        assert!(matches!(viewer.activate(hit(slot), None), Effect::Redraw));
        assert_eq!(
            viewer
                .expanded_images()
                .map(|(owner, _)| owner.slot)
                .collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn ag_preview_rows_wrap_and_share_the_blank_collapse_target() {
    let mut rows = super::PreviewRows::new(20);
    let a = rows.place(8, 5);
    let b = rows.place(8, 6);
    let c = rows.place(6, 3);
    assert_eq!(a, Rect::new(0, 0, 8, 5));
    assert_eq!(b, Rect::new(9, 0, 8, 6));
    assert_eq!(c, Rect::new(0, 7, 6, 3));
    let blank = Rect::new(17, 0, 3, 6);
    assert_eq!(
        super::collapse_targets(&[(a, true), (b, true), (c, false)], 20),
        [(0, blank), (1, blank)]
    );
}

#[test]
fn ag_draft_preview_keys_enter_from_the_last_attachment_and_leave_the_last_row() {
    use crossterm::event::KeyCode;

    let area = ratatui::layout::Rect::new(0, 0, 1, 1);
    let images = [crate::Hit {
        owner: None,
        area,
        attachment: crate::Attachment::Data("image".into()),
        action: crate::Action::Toggle,
        hover: area,
    }];
    assert_eq!(
        crate::draft_navigation(&images, None, KeyCode::Up, true, |_| false),
        crate::DraftNavigation::Focus(Some(0)),
    );
    assert_eq!(
        crate::draft_navigation(&images, Some(0), KeyCode::Down, true, |_| false),
        crate::DraftNavigation::Focus(None),
    );
    assert_eq!(
        crate::draft_navigation(&images, Some(0), KeyCode::Enter, true, |_| true),
        crate::DraftNavigation::Activate(0, crate::Action::Fullscreen),
    );
}

#[test]
fn ag_small_preview_toolbar_fits_beside_larger_siblings() {
    for (width, expected) in [
        (6, ["[Open]", "[Full]", "[Del]"]),
        (11, ["[Open]", "[Full]", "[Remove]"]),
        (12, ["[Open]", "[Full]", "[Remove]"]),
        (19, ["[Open externally]", "[Full screen]", "[Remove]"]),
        (20, ["[Open externally]", "[Full screen]", "[Remove]"]),
    ] {
        let image = Rect::new(43, 10, width, 6);
        for (corners, count) in [(super::Corners::Draft, 3), (super::Corners::Preview, 2)] {
            if corners == super::Corners::Preview && width >= 13 {
                continue;
            }
            let buttons = corners.below(image).collect::<Vec<_>>();
            assert_eq!(buttons.len(), count);
            for (index, (area, label, action)) in buttons.into_iter().enumerate() {
                assert_eq!(
                    area,
                    Rect::new(image.x, image.bottom() + 1 + index as u16, width, 1)
                );
                assert_eq!(label, expected[index]);
                assert_eq!(
                    action,
                    [Action::External, Action::Fullscreen, Action::Remove][index]
                );
            }
        }
    }
    let image = Rect::new(43, 10, 31, 4);
    assert_eq!(super::Corners::Draft.below(image).count(), 0);
    assert_eq!(super::Corners::Draft.buttons(image).count(), 3);
}

#[test]
fn ag_controls_stay_inside_the_active_thumbnail() {
    for corners in [super::Corners::Draft, super::Corners::Preview] {
        for width in 6..=30 {
            let mut rows = super::PreviewRows::new(12 + width);
            rows.place_preview(11, 6, corners);
            let right = rows.place_preview(width, 6, corners);
            let next = rows.place_preview(11, 6, corners);
            let buttons = corners.below(right).collect::<Vec<_>>();
            assert_eq!(
                buttons.len(),
                if corners == super::Corners::Draft {
                    3
                } else {
                    2
                }
            );
            for (area, label, _) in buttons {
                assert!(area.x >= right.x && area.right() <= right.right());
                assert!(area.y > right.bottom() && area.bottom() <= next.y);
                assert!(label.len() <= usize::from(area.width));
            }
        }
    }
}

#[test]
fn ag_wrapped_previews_leave_room_for_every_remove_button() {
    let mut rows = super::PreviewRows::new(20);
    let small = rows.place_preview(6, 3, super::Corners::Draft);
    let neighbor = rows.place_preview(12, 4, super::Corners::Draft);
    let wrapped = rows.place_preview(20, 5, super::Corners::Draft);
    assert_eq!(neighbor.y, small.y);
    assert_eq!(wrapped.y, neighbor.bottom() + 4);
}
