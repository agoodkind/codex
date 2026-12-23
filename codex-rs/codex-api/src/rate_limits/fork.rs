//! [ag] Fork additions to `rate_limits`.

use super::*;

/// [ag] Keep the provider's counts separate from ChatGPT subscription windows.
pub fn parse_provider_rate_limits(
    headers: &HeaderMap,
    provider: &str,
    model: &str,
    observed_at_ms: i64,
) -> Option<ProviderRateLimits> {
    let read = |resource: &str| {
        let value = |field: &str| {
            parse_header_str(headers, &format!("x-ratelimit-{field}-{resource}")).map(str::trim)
        };
        let count = |field| value(field)?.parse::<u64>().ok();
        let limit = count("limit");
        let remaining = count("remaining").filter(|left| limit.is_none_or(|max| *left <= max));
        let resets_at_ms = value("reset")
            .and_then(reset_delay_ms)
            .and_then(|delay| observed_at_ms.checked_add(delay));
        let reading = ProviderLimit {
            limit,
            remaining,
            resets_at_ms,
        };
        (reading != ProviderLimit::default()).then_some(reading)
    };
    let requests = read("requests");
    let tokens = read("tokens");
    let project_tokens = read("project-tokens");
    if requests.is_none() && tokens.is_none() && project_tokens.is_none() {
        return None;
    }
    Some(ProviderRateLimits {
        provider: provider.to_owned(),
        model: model.to_owned(),
        observed_at_ms,
        requests,
        tokens,
        project_tokens,
    })
}

/// Reset headers use durations such as 6m0s, 1.5s or 250ms.
pub(crate) fn reset_delay_ms(mut value: &str) -> Option<i64> {
    let mut total = 0_i64;
    let mut previous = i64::MAX;
    while !value.is_empty() {
        let end = value.find(|ch: char| !ch.is_ascii_digit() && ch != '.')?;
        let (number, suffix) = value.split_at(end);
        let (scale, rest) = [
            ("ms", 1_i64),
            ("s", 1_000),
            ("m", 60_000),
            ("h", 3_600_000),
            ("d", 86_400_000),
        ]
        .into_iter()
        .find_map(|(unit, scale)| Some((scale, suffix.strip_prefix(unit)?)))?;
        if scale >= previous {
            return None;
        }
        let (whole, fraction) = number.split_once('.').unwrap_or((number, "0"));
        let whole = whole.parse::<i64>().ok()?.checked_mul(scale)?;
        if fraction.len() > 9 {
            return None;
        }
        let fractional_ms =
            fraction.parse::<i64>().ok()? * scale / 10_i64.pow(fraction.len() as u32);
        total = total.checked_add(whole)?.checked_add(fractional_ms)?;
        previous = scale;
        value = rest;
    }
    (previous != i64::MAX).then_some(total)
}
