//! [ag] Only /clear copies a stash. The original chat keeps its own draft.

use codex_app_server_protocol::ThreadStartSource;

pub(super) fn inherited<Draft>(
    source: Option<ThreadStartSource>,
    snapshot: impl FnOnce() -> Option<Draft>,
) -> Option<Draft> {
    match source {
        Some(ThreadStartSource::Clear) => snapshot(),
        Some(ThreadStartSource::Startup) | None => None,
    }
}
