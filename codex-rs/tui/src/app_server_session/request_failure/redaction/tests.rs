use serde_json::json;

#[test]
fn ag_diagnostics_remove_nested_credentials_and_payloads_before_display() {
    let mut data = json!({"details": [{"Api-Key": "private", "env": {"name": "private"}}], "reason": "busy\nretry\u{1b}"});
    super::redact_data(&mut data);
    assert_eq!(
        data,
        json!({"details": [{"Api-Key": "[REDACTED]", "env": "[REDACTED]"}], "reason": "busy\nretry"})
    );
}
