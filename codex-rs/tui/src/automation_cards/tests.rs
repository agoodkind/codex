use super::*;
use serde_json::json;

#[test]
fn ag_automation_recurrence_rejects_calendar_rules_and_duplicate_intervals() {
    assert_eq!(
        recurrence::interval("RRULE:FREQ=HOURLY;INTERVAL=2").as_deref(),
        Some("Every 2 hours")
    );
    assert_eq!(recurrence::interval("RRULE:FREQ=WEEKLY;BYDAY=MO"), None);
    assert_eq!(
        recurrence::interval("RRULE:FREQ=DAILY;INTERVAL=1;INTERVAL=2"),
        None
    );
}

#[test]
fn ag_automation_references_resolve_against_the_recorded_snapshot() {
    let mut cards = Cards::default();
    let line =
        "\u{e200}genui\u{e202}{\"type\":\"display_automation\",\"automation_id\":\"a\"}\u{e201}";
    cards.record(&[json!({"id":"a","title":"Check mail"})]);
    let earlier = cards.clone();
    cards.record(&[json!({"id":"a","title":""})]);
    assert_eq!(
        directive::resolve(&earlier, line).unwrap().unwrap().title,
        "Check mail"
    );
    assert!(matches!(directive::resolve(&cards, line), Some(None)));
    assert!(directive::resolve(&earlier, "plain text").is_none());
}
