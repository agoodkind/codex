use super::Summary;
use crate::json::Output;
use crate::json::Section;
use serde_json::json;

#[test]
fn ag_nested_tool_json_keeps_plain_lines_and_deduplicates_the_result() {
    let mut rows = Vec::new();
    let included = Output {
        width: 80,
        exceeds_limits: |_, _| false,
        emit: &mut |section| match section {
            Section::Json(text) => rows.push((true, text.to_owned())),
            Section::Raw(text) => rows.push((false, text.to_owned())),
        },
    }
    .append_output(
        "before\n{\"type\":\"text\",\"text\":\"[1,2]\"}\nafter",
        Some(&json!([1, 2])),
    );
    assert!(included);
    assert_eq!(
        rows,
        [
            (false, "before\n".to_owned()),
            (true, "[1, 2]".to_owned()),
            (false, "after".to_owned())
        ]
    );
}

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
