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
fn ag_fullscreen_fits_an_8k_display_and_bounds_larger_rasters() {
    for sixel in [true, false] {
        let mut tile = super::Tile {
            extent: (480, 135),
            cell_size: (16, 32),
            sixel,
        };
        let source = (16000, 9000);
        assert_eq!(
            tile.fit_tile(source, super::Surface::Lightbox),
            Some((7680, 4320))
        );
        for (surface, limit) in [
            (super::Surface::Inline, 8_000_000),
            (super::Surface::Lightbox, super::MAX_PIXEL_BYTES / 4),
        ] {
            tile.extent = (1000, 300);
            let (width, height) = tile.fit_tile(source, surface).unwrap();
            assert!(width as usize * height as usize <= limit);
        }
    }
}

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
fn ag_arrow_keys_select_the_same_corners_across_wrapped_rows() {
    use crate::DraftNavigation::Activate;
    use crate::DraftNavigation::Focus;
    use crate::DraftNavigation::Leave;
    use Action::Fullscreen;
    use Action::Remove;
    use Action::Widen;
    use crossterm::event::KeyCode::Down;
    use crossterm::event::KeyCode::Enter;
    use crossterm::event::KeyCode::Left;
    use crossterm::event::KeyCode::Right;
    use crossterm::event::KeyCode::Up;
    let steps = [
        (Up, 0, Remove),
        (Down, 0, Fullscreen),
        (Up, 0, Remove),
        (Right, 1, Remove),
        (Left, 0, Remove),
        (Down, 0, Fullscreen),
        (Right, 1, Remove),
        (Down, 1, Fullscreen),
        (Left, 1, Widen),
        (Left, 0, Fullscreen),
        (Left, 0, Widen),
    ];
    for width in [12, 25] {
        let mut rows = super::PreviewRows::new(width);
        let images = ["first", "second"].map(|name| {
            let area = rows.place(12, 6);
            Hit {
                owner: None,
                area,
                hover: area,
                attachment: Attachment::Data(name.into()),
                action: Action::Toggle,
            }
        });
        let mut focus = None;
        assert_eq!(
            crate::draft_navigation(&images, focus, Up, false),
            crate::DraftNavigation::Clear
        );
        for (key, index, action) in steps {
            assert_eq!(
                crate::draft_navigation(&images, focus, key, true),
                Focus(index, action)
            );
            focus = Some((index, action));
            assert_eq!(
                crate::draft_navigation(&images, focus, Enter, true),
                Activate(index, action)
            );
        }
        assert_eq!(crate::draft_navigation(&images, focus, Down, true), Leave);
    }
}

#[test]
fn ag_corner_icons_stay_in_the_image_at_every_size() {
    for (width, height) in [(6, 2), (6, 3), (12, 6), (18, 9), (36, 6)] {
        let area = Rect::new(7, 4, width, height);
        for corners in [super::Corners::Preview, super::Corners::Draft] {
            let buttons = corners.buttons(area).collect::<Vec<_>>();
            assert_eq!(
                buttons.len(),
                if corners == super::Corners::Draft {
                    3
                } else {
                    2
                }
            );
            for (rect, _, action) in buttons {
                assert_eq!(area.intersection(rect), rect);
                match action {
                    Action::Remove => assert_eq!((rect.right(), rect.y), (area.right(), area.y)),
                    Action::Widen => assert_eq!((rect.x, rect.bottom()), (area.x, area.bottom())),
                    Action::Fullscreen => {
                        assert_eq!((rect.right(), rect.bottom()), (area.right(), area.bottom()))
                    }
                    _ => panic!("unexpected inline action"),
                }
            }
        }
    }
}
