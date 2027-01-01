use super::*;

#[test]
fn ag_single_click_waits_for_an_unchanged_target_and_double_click_selects() {
    let pressed = Instant::now();
    let clicks = |count| Some((pressed, 0, 0, count));
    assert_eq!(
        detail_deadline(clicks(1), true, || true),
        Some(pressed + MULTI_CLICK_INTERVAL)
    );
    assert_eq!(detail_deadline(clicks(1), true, || false), None);
    assert_eq!(detail_deadline(clicks(2), true, || true), None);
    assert_eq!(
        Press::classify(2, true, true, false, || false),
        Press::Select
    );
    assert_eq!(Press::classify(2, true, true, true, || true), Press::Ignore);
    assert_eq!(Press::classify(3, true, true, true, || true), Press::Select);
}

#[test]
fn ag_release_opens_only_the_link_under_the_original_press() {
    assert_eq!(
        Release::resolve(true, true, Some("a"), || Some("a")),
        Release::Open("a")
    );
    assert_eq!(
        Release::resolve(true, true, Some("a"), || Some("b")),
        Release::Detail
    );
    assert_eq!(
        Release::resolve(false, true, Some("a"), || Some("a")),
        Release::Selection
    );
}
