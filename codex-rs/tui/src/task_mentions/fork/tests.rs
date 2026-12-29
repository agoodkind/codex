use super::*;
use std::cell::Cell;

#[tokio::test(start_paused = true)]
async fn ag_chat_mentions_retry_until_readable() {
    let checks = Cell::new(0);
    let warned = Cell::new(false);
    let ready = Cell::new(false);
    let search = wait_until_readable(
        || async {
            checks.set(checks.get() + 1);
            ready.get()
        },
        || warned.set(true),
    );
    tokio::pin!(search);
    assert!(futures::poll!(&mut search).is_pending());
    assert!(warned.get());
    tokio::time::advance(Duration::from_millis(250)).await;
    assert!(futures::poll!(&mut search).is_pending());
    assert_eq!(checks.get(), 2);
    ready.set(true);
    tokio::time::advance(Duration::from_millis(500)).await;
    assert!(futures::poll!(&mut search).is_ready());
}
