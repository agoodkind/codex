use super::TextLayout;
use crate::terminal_hyperlinks::HyperlinkLine;
use pretty_assertions::assert_eq;

const URL: &str = "https://example.com/pull/123";

fn summary() -> TextLayout {
    let mut label = HyperlinkLine::from("See ");
    label.push_span("#123".into(), Some(URL));
    TextLayout::new(vec!["activity".into(), "details".into()], 20)
        .with_control_line(label, "activity".len())
}

#[test]
fn ag_control_link_tracks_visible_columns_across_resize() {
    let mut layout = summary();
    for (width, columns) in [(20, 8..12), (8, 6..8), (5, 5..5), (20, 8..12)] {
        layout = layout.rewrap(width);
        let row = layout.disclosure_row().expect("activity control");
        for column in 0..=width {
            let destination = layout
                .raw_link_at(row, column)
                .and_then(|link| link.interaction_destination());
            assert_eq!(
                destination.as_deref(),
                columns.contains(&column).then_some(URL),
                "width {width}, column {column}"
            );
        }
        assert_eq!(
            layout.activity_content(),
            ("activity\ndetails", Some("See #123"))
        );
    }
}

#[test]
fn ag_control_link_follows_wrapped_activity_before_details() {
    let layout = summary().rewrap(7);
    let row = layout.disclosure_row().expect("activity control");
    assert_eq!(row, 2);
    assert_eq!(layout.position_at(row, 5), "activity".len());
    assert!(layout.raw_link_at(row, 5).is_some());
    assert!(layout.raw_link_at(row - 1, 5).is_none());
    assert!(layout.raw_link_at(row + 1, 5).is_none());
}
