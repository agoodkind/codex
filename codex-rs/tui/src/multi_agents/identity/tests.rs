use super::*;
use crate::history_cell::HistoryCell;
use pretty_assertions::assert_eq;
use ratatui::style::Modifier;

fn assert_chat_model_style(label: &Span<'_>) {
    assert!(label.style.add_modifier.contains(Modifier::ITALIC));
    assert!(label.style.add_modifier.contains(Modifier::DIM));
    assert!(label.style.sub_modifier.contains(Modifier::BOLD));
}

#[test]
fn ag_agent_model_footer_fits_narrow_panes() {
    let label = model_footer(Some("Neon xyz".into()), 6, true);
    assert_eq!(label.to_string(), "Neon …");
    for colors in [true, false] {
        let status = crate::bottom_pane::status_line_from_segments(
            [(
                crate::bottom_pane::StatusLineItem::ModelWithReasoning,
                "GPT-6 Luna".into(),
            )],
            colors,
            None,
            None,
        )
        .unwrap();
        let footer = model_footer(Some("GPT-6 Luna".into()), 80, colors);
        assert_eq!(footer, status.line);
        if colors {
            assert!(footer.spans[0].style.fg.is_some());
            assert!(
                label
                    .spans
                    .iter()
                    .all(|span| span.style == footer.spans[0].style)
            );
        }
    }
    assert_eq!(model_footer(None, 80, true).width(), 0);
}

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
            message: None,
            model: Some("Neon xyz".into()),
            reasoning_effort: None,
            id: "item".into(),
            kind,
            agent_thread_id: id.to_string(),
            agent_path: "/root/design/ui_planner".into(),
        };
        let first = sub_agent_activity_history_cell(&item, |_| AgentMetadata::default()).unwrap();
        assert_eq!(
            first.raw_lines()[0].to_string(),
            format!("• {action} UI planner [Neon xyz]")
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
            format!("• {action} Turing (UI planner) [Neon xyz]")
        );
        let suffix = lines[0].line.spans.last().unwrap();
        assert_eq!(suffix.content, " [Neon xyz]");
        assert_chat_model_style(suffix);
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
