#![cfg(test)]

//! The active call follows the tool names in a collapsed summary.

use super::*;
use crate::history_cell::PlainHistoryCell;
use pretty_assertions::assert_eq;

#[test]
fn tool_group_keeps_only_the_last_label_from_the_newest_cell() {
    let older = PlainHistoryCell::new(Vec::new()).with_tool_label("older".into());
    let cells: &[Arc<dyn HistoryCell>] = &[Arc::new(older)];
    for (latest, summary) in [
        (
            "Searching for a\nb",
            "Called older, read, and search · Searching for a …",
        ),
        ("", "Called older, read, and search · "),
    ] {
        let mut details = TurnDetails::default();
        details.live.0 = vec!["Read file".into(), latest.into()];
        details.live.4 = vec!["read".into(), "search".into()];
        details.index_turn(
            cells,
            /*latest*/ true,
            /*active*/ None,
            &mut Default::default(),
            /*snapshot*/ None,
        );
        let Some(TurnRow::Tools(group)) = &details.rows[0].row else {
            panic!("expected a summary for the three calls");
        };
        assert_eq!(group.header(">").line.to_string(), format!("> {summary}"));
        assert_eq!(group.last_call.as_deref(), Some(latest));
    }
}
