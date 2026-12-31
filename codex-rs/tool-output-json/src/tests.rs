use super::Output;
use super::Section;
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
