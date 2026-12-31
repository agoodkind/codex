use super::*;

#[test]
fn ag_navigation_uses_actual_control_rows_and_returns_to_the_group() {
    let controls = || [(3, "first"), (9, "second")].into_iter();
    assert_eq!(
        navigate(controls(), 1, None, false),
        Focus::Tool(3, "first")
    );
    assert_eq!(
        navigate(controls(), 1, Some(3), false),
        Focus::Tool(9, "second")
    );
    assert_eq!(
        navigate(controls(), 1, Some(9), true),
        Focus::Tool(3, "first")
    );
    assert_eq!(navigate(controls(), 1, Some(3), true), Focus::Group);
    assert_eq!(navigate(controls(), 1, None, true), Focus::Outside);
    assert_eq!(navigate(controls(), 1, Some(9), false), Focus::Outside);
}

#[test]
fn ag_links_keep_priority_over_group_and_tool_controls() {
    assert!(!clickable(true, false, || true));
    assert!(!clickable(false, true, || true));
    assert!(clickable(false, true, || false));
    assert!(!clickable(false, false, || false));
    assert_eq!(collapsed_control(Some("Search files")), "⌕");
    assert_eq!(collapsed_control(Some("Read file")), "▸");
    assert_eq!(collapsed_control(None), "▸");
}
