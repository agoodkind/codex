use super::Popup;
use crate::bottom_pane::mentions_v2::build_search_catalog;
use crate::bottom_pane::mentions_v2::candidate::Candidate;
use crate::bottom_pane::mentions_v2::candidate::MentionType;
use crate::bottom_pane::mentions_v2::candidate::Selection;
use crate::bottom_pane::mentions_v2::render::POPUP_HEIGHT;
use crate::task_mentions::ChatSearchStatus;
use crate::task_mentions::TaskMention;
use crate::thread_label::ThreadLabelStyle;
use pretty_assertions::assert_eq;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::WidgetRef;

fn plugin() -> Candidate {
    Candidate {
        updated_at: None,
        display_name: "Calendar".into(),
        description: None,
        search_terms: Vec::new(),
        mention_type: MentionType::Plugin,
        label_style: ThreadLabelStyle::Plain,
        selection: Selection::Tool {
            insert_text: "@Calendar".into(),
            path: Some("plugin://calendar".into()),
        },
    }
}

fn render(popup: &Popup, width: u16) -> String {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, POPUP_HEIGHT));
    popup.render_ref(buffer.area, &mut buffer);
    buffer
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect()
}

#[test]
fn ag_chat_mentions_filter_wraps_and_preserves_the_selected_reference() {
    let tasks = ["Other chat", "resume-engine-ci-cutover"].map(|title| TaskMention {
        updated_at: None,
        thread_id: title.into(),
        title: title.into(),
        label_style: ThreadLabelStyle::Plain,
        cwd: String::new(),
    });
    let mut candidates = build_search_catalog(None, None, &tasks);
    candidates.push(plugin());
    let mut popup = Popup::new(candidates, "", true);
    let narrow = render(&popup, 40);
    assert!(narrow.contains("Chats"));
    assert!(narrow.contains("Other chat"));
    assert!(!narrow.contains("Calendar"));
    popup.previous_search_mode();
    assert_eq!(popup.selected(), Some(plugin().selection));
    popup.next_search_mode();
    popup.set_query("resume-engi");
    let selected = Some(Selection::Tool {
        insert_text: "@resume-engine-ci-cutover".into(),
        path: Some("thread://resume-engine-ci-cutover".into()),
    });
    assert_eq!(popup.selected(), selected);
    popup.next_search_mode();
    assert_eq!(popup.selected(), selected);
    popup.set_query("");
    assert!(render(&popup, 80).contains("Calendar"));
}

#[test]
fn ag_identical_chat_titles_insert_the_selected_thread() {
    let tasks = ["newer", "older"].map(|id| TaskMention {
        thread_id: id.into(),
        title: "benchmark".into(),
        label_style: ThreadLabelStyle::Plain,
        cwd: "/project".into(),
        updated_at: None,
    });
    let mut popup = Popup::new(build_search_catalog(None, None, &tasks), "bench", true);
    for id in ["newer", "older"] {
        assert_eq!(
            popup.selected(),
            Some(Selection::Tool {
                insert_text: "@benchmark".into(),
                path: Some(format!("thread://{id}")),
            })
        );
        popup.move_down();
    }
}

#[test]
fn ag_chat_mentions_warning_keeps_other_results_selectable() {
    let mut popup = Popup::new(vec![plugin()], "", true);
    popup.next_search_mode();
    popup.set_chat_search_status(ChatSearchStatus::Unavailable);
    let warning = "Chat mentions unavailable";
    let all = render(&popup, 80);
    assert!(all.contains(warning));
    assert!(all.contains("Calendar"));
    assert_eq!(popup.selected(), Some(plugin().selection));
    popup.next_search_mode();
    assert!(!render(&popup, 80).contains(warning));
    popup.next_search_mode();
    assert!(!render(&popup, 80).contains(warning));
    popup.next_search_mode();
    assert!(render(&popup, 40).contains(warning));
    assert_eq!(popup.selected(), None);
    popup.set_chat_search_status(ChatSearchStatus::Complete);
    assert!(render(&popup, 40).contains("No matches"));
}
