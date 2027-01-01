use super::count_summary;
use super::source_category;
use pretty_assertions::assert_eq;

#[test]
fn source_category_coarsens_structured_sources() {
    assert_eq!(source_category("cli"), "cli");
    assert_eq!(
        source_category(r#"{"subagent":"memory_consolidation"}"#),
        "subagent:memory_consolidation"
    );
    assert_eq!(
        source_category(
            r#"{"subagent":{"thread_spawn":{"parent_thread_id":"00000000-0000-0000-0000-000000000001","depth":2}}}"#,
        ),
        "subagent:thread_spawn"
    );
}

#[test]
fn count_summary_caps_distinct_values() {
    let summary = count_summary(["a", "b", "c", "d", "e", "f", "g", "h", "i"].into_iter());

    assert_eq!(
        summary,
        "a=1, b=1, c=1, d=1, e=1, f=1, g=1, h=1, other=1 across 1 categories"
    );
}
