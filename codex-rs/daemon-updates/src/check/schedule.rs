use super::*;

pub(super) fn after(now: u64, delay: Duration) -> u64 {
    now.saturating_add(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX))
}

pub fn retry_delay(failures: u32, interval: Duration, jitter: f64) -> Duration {
    let base = match failures {
        1 => 15,
        2 => 30,
        3 => 60,
        4 => 120,
        _ => 300,
    };
    Duration::from_secs(base)
        .mul_f64(1.0 + 0.1 * jitter)
        .min(interval)
        .min(Duration::from_secs(300))
}
