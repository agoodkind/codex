use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_provider_limits_preserve_independent_counts_and_reset_times() {
    let mut headers = HeaderMap::new();
    for (key, value) in [
        ("x-ratelimit-limit-requests", "60"),
        ("x-ratelimit-remaining-requests", "59"),
        ("x-ratelimit-reset-requests", "250ms"),
        ("x-ratelimit-remaining-tokens", "123"),
        ("x-ratelimit-reset-tokens", "6m0s"),
        ("x-ratelimit-limit-project-tokens", "1000"),
        ("x-ratelimit-remaining-project-tokens", "0"),
        ("x-ratelimit-reset-project-tokens", "1.5s"),
    ] {
        headers.insert(key, HeaderValue::from_static(value));
    }
    assert_eq!(
        parse_provider_rate_limits(&headers, "custom", "model", 10_000),
        Some(ProviderRateLimits {
            provider: "custom".into(),
            model: "model".into(),
            observed_at_ms: 10_000,
            requests: Some(ProviderLimit {
                limit: Some(60),
                remaining: Some(59),
                resets_at_ms: Some(10_250),
            }),
            tokens: Some(ProviderLimit {
                limit: None,
                remaining: Some(123),
                resets_at_ms: Some(370_000),
            }),
            project_tokens: Some(ProviderLimit {
                limit: Some(1000),
                remaining: Some(0),
                resets_at_ms: Some(11_500),
            }),
        }),
    );
}

#[test]
fn ag_provider_limits_discard_invalid_values_without_losing_other_limits() {
    let mut headers = HeaderMap::new();
    let read = |headers: &HeaderMap| parse_provider_rate_limits(headers, "custom", "model", 100);
    assert_eq!(read(&headers), None);
    headers.insert(
        "x-ratelimit-remaining-tokens",
        HeaderValue::from_static("-1"),
    );
    headers.insert(
        "x-ratelimit-limit-requests",
        HeaderValue::from_static("unknown"),
    );
    for value in ["", "100", "1ms2s", "1s?", "1.2.3m", "9223372036854775807ms"] {
        headers.insert("x-ratelimit-reset-tokens", HeaderValue::from_static(value));
        assert_eq!(read(&headers), None);
    }
    headers.insert(
        "x-ratelimit-remaining-requests",
        HeaderValue::from_static("8"),
    );
    assert_eq!(read(&headers).and_then(|r| r.requests?.remaining), Some(8));
}
