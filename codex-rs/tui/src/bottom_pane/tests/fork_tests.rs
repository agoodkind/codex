//! [ag] CLI restart tests for open forms.

use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_cli_restart_allows_replayed_approval_choices() {
    let (tx, _rx) = unbounded_channel();
    let mut pane = test_pane(AppEventSender::new(tx));
    pane.push_approval_request(exec_request(), &Features::default());
    assert!(pane.has_active_modal());
    assert!(pane.can_restart_with_draft());
    pane.push_user_input_request(UserInputRequest {
        request_id: codex_app_server_protocol::RequestId::String("question".into()),
        thread_id: codex_protocol::ThreadId::new(),
        is_blocking: true,
        questions: vec![codex_app_server_protocol::ToolRequestUserInputQuestion {
            id: "answer".into(),
            header: "Destination".into(),
            question: "Where should I save the report?".into(),
            is_other: false,
            is_secret: false,
            options: None,
        }],
    });
    pane.handle_paste("partial answer".into());
    assert!(pane.can_restart_with_draft());
    assert_eq!(pane.restart_forms().len(), 1);
}
