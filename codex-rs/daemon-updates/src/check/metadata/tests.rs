use super::*;
use pretty_assertions::assert_eq;
use std::time::UNIX_EPOCH;

#[test]
fn ag_manual_refresh_respects_retry_after_before_bypassing_the_cache() {
    let now = UNIX_EPOCH + INTERVAL;
    let delay = Duration::from_secs(20);
    assert_eq!(
        cached(Some(now), Some(now + delay), now, true),
        Cache::RetryAfter(delay)
    );
    assert_eq!(cached(Some(now), Some(now), now, true), Cache::Refresh);
    assert_eq!(cached(Some(now), None, now, false), Cache::Reuse);
    assert_eq!(cached(Some(UNIX_EPOCH), None, now, false), Cache::Refresh);
    assert_eq!(cached(Some(now + delay), None, now, false), Cache::Refresh);
}

#[test]
fn ag_only_a_valid_retry_deadline_makes_forbidden_transient() {
    let now = UNIX_EPOCH + INTERVAL;
    let delay = retry_after(" 15 ", now, |_| panic!("numeric delay"));
    assert_eq!(delay, Some(Duration::from_secs(15)));
    assert!(transient_http(403, delay));
    assert!(!transient_http(
        403,
        retry_after("past", now, |_| Some(UNIX_EPOCH))
    ));
    assert!(!transient_http(404, delay));
    assert!(transient_http(429, None));
    assert!(transient_http(503, None));
    assert_eq!(
        classify_io(ErrorKind::ConnectionReset),
        ("connectionReset", true)
    );
    assert_eq!(classify_io(ErrorKind::PermissionDenied), ("io", false));
}
