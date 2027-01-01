use super::SubscriptionState;
use super::ThreadEvictionPolicy;
use std::time::Duration;
use tokio::time::Instant;

pub(super) fn target(
    state: SubscriptionState,
    relay_only: bool,
    since: Instant,
    last_activity: Instant,
    delay: Duration,
) -> Option<(Instant, ThreadEvictionPolicy)> {
    let policy = match state {
        SubscriptionState::Owned => return None,
        SubscriptionState::Observed if relay_only => return None,
        SubscriptionState::Observed => ThreadEvictionPolicy::PreserveSessionState,
        SubscriptionState::Unsubscribed => ThreadEvictionPolicy::Standard,
    };
    Some((since.max(last_activity).checked_add(delay)?, policy))
}
