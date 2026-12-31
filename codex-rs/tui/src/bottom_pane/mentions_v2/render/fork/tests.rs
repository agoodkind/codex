use super::super::build_line;
use crate::bottom_pane::mentions_v2::build_search_catalog;
use crate::task_mentions::TaskMention;
use crate::thread_label::ThreadLabelStyle;
use chrono::DateTime;
use chrono::Duration;
use pretty_assertions::assert_eq;

#[test]
fn ag_chat_ages_align_before_titles_at_different_widths() {
    let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
    let tasks = [
        Some(now - Duration::minutes(18)),
        Some(now - Duration::days(2)),
        None,
    ]
    .map(|updated_at| TaskMention {
        updated_at,
        thread_id: "id".into(),
        title: "benchmark".into(),
        label_style: ThreadLabelStyle::Plain,
        cwd: "/project".into(),
    });
    let candidates = build_search_catalog(None, None, &tasks);
    for width in [40, 100] {
        let expected = ["   18m ago", "    2d ago", "         -"];
        for (candidate, prefix) in candidates.iter().zip(expected) {
            let row = candidate.to_result(None, 0);
            let line = build_line(&row, false, width, 9, now);
            assert_eq!(line.width(), width);
            let text = line.to_string();
            assert!(text.starts_with(&format!("{prefix}  benchmark  /project")));
        }
    }
}
