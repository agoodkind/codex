use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_cli_restart_restores_the_matching_mcp_form() {
    let (tx, mut rx) = test_sender();
    let request = from_form_request(
        ThreadId::new(),
        form_request(
            "Destination",
            serde_json::json!({
                "type": "object", "properties": {"city":{"type":"string","title":"City"}},
                "required":["city"]
            }),
            None,
        ),
    )
    .unwrap();
    let mut first =
        McpServerElicitationOverlay::new(request.clone(), tx.clone(), true, false, true);
    first.handle_paste("Boston".into());
    first.composer.set_current_cursor(3);
    let encoded = serde_json::to_vec(&first.restart_form().unwrap()).unwrap();
    let saved = serde_json::from_slice(&encoded).unwrap();
    let mut other = request.clone();
    other.server_name = "different".into();
    let mut unrelated = McpServerElicitationOverlay::new(other, tx.clone(), true, false, true);
    assert!(!unrelated.restore_restart_form(&saved));
    let mut reopened = McpServerElicitationOverlay::new(request, tx, true, false, true);
    assert!(reopened.restore_restart_form(&saved));
    assert_eq!(reopened.composer.current_text(), "Boston");
    assert_eq!(reopened.composer.current_cursor(), 3);
    assert!(rx.try_recv().is_err());
}
