use super::*;
use crate::history_cell::HistoryCell;
use pretty_assertions::assert_eq;

#[test]
fn ag_nested_activity_refresh_keeps_the_job_link_and_thread_color() {
    let id = ThreadId::new();
    for (kind, action) in [
        (SubAgentActivityKind::Started, "Spawned"),
        (SubAgentActivityKind::Completed, "Completed"),
        (SubAgentActivityKind::Interacted, "Sent message to"),
        (SubAgentActivityKind::Interrupted, "Interrupted"),
    ] {
        let item = ThreadItemPayload::SubAgentActivity {
            model: None,
            reasoning_effort: None,
            id: "item".into(),
            kind,
            agent_thread_id: id.to_string(),
            agent_path: "/root/design/ui_planner".into(),
        };
        let first = sub_agent_activity_history_cell(&item, |_| AgentMetadata::default()).unwrap();
        assert_eq!(
            first.raw_lines()[0].to_string(),
            format!("• {action} UI planner")
        );
        let ready = first
            .refreshed(|thread| {
                assert_eq!(thread, id);
                AgentMetadata {
                    agent_nickname: Some("Turing".into()),
                    agent_role: None,
                }
            })
            .unwrap();
        let lines = ready.transcript_hyperlink_lines(80);
        assert_eq!(
            lines[0].line.to_string(),
            format!("• {action} Turing (UI planner)")
        );
        assert_eq!(lines[0].hyperlinks.len(), 1);
        assert_eq!(
            lines[0]
                .line
                .spans
                .iter()
                .find(|span| span.content == "Turing")
                .unwrap()
                .style
                .fg,
            Some(crate::thread_color::thread_color(id))
        );
        assert!(!ready.needs_names());
        assert!(
            ready
                .display_lines(12)
                .iter()
                .all(|line| !line.to_string().contains("/root"))
        );
    }
}
