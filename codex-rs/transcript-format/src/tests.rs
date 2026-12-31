use super::Summary;

#[test]
fn ag_group_duration_waits_for_the_last_summary() {
    let mut first = Summary::default();
    first.timing(Some(1), Some(601));
    first.finish();
    let mut second = Summary::default();
    second.timing(Some(900), Some(1_500));
    assert_eq!(
        Summary::heading(&mut [&first, &second].into_iter()),
        "Thinking"
    );
    second.finish();
    assert_eq!(
        Summary::heading(&mut [&first, &second].into_iter()),
        "Thought for 1s"
    );
}
