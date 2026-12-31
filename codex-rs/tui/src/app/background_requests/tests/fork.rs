use super::*;

#[test]
fn ag_provider_quota_reads_require_matching_identity() {
    let mut response: GetAccountRateLimitsResponse = serde_json::from_value(serde_json::json!({
        "rateLimits": {
            "limitId": "work",
            "limitName": "Work",
            "secondary": {"usedPercent": 20, "windowDurationMins": 10080}
        }
    }))
    .unwrap();
    assert!(matches_provider_usage(&response, "work"));
    assert!(!matches_provider_usage(&response, "personal"));
    response.account_id = Some("chatgpt-account".into());
    assert!(!matches_provider_usage(&response, "work"));
    response.account_id = None;
    response.rate_limits.secondary = None;
    assert!(!matches_provider_usage(&response, "work"));
}
