//! [ag] Preserve a terminal's local input separately from the daemon's live turn.

use crate::chatwidget::RestartInput;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

const MAX_TRANSFER: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    pub(crate) thread: ThreadId,
    pub(crate) input: RestartInput,
    #[serde(default)]
    pub(crate) resume_token: Option<String>,
    pub(crate) parked: HashMap<ThreadId, RestartInput>,
    pub(crate) home: PathBuf,
    pub(crate) cwd: PathBuf,
    pub(crate) inline: bool,
}

// The launcher retains opaque bytes until the new client acknowledges its first frame.
// Never include draft text, attachments or user paths in exit diagnostics.
#[derive(Clone, Serialize, Deserialize)]
pub struct Restart {
    candidate: PathBuf,
    thread: ThreadId,
    cwd: PathBuf,
    home: PathBuf,
    inline: bool,
    input: String,
}

impl std::fmt::Debug for Restart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Restart")
            .field("thread", &self.thread)
            .finish_non_exhaustive()
    }
}

impl Restart {
    pub(crate) fn new(candidate: PathBuf, session: Session) -> anyhow::Result<Self> {
        let input = serde_json::to_string(&session)?;
        let restart = Self {
            candidate,
            thread: session.thread,
            home: session.home,
            cwd: session.cwd,
            inline: session.inline,
            input,
        };
        // Consecutive updates must also fit the launcher's framed request.
        anyhow::ensure!(
            serde_json::to_vec(&restart)?.len() <= MAX_TRANSFER,
            "The draft and attachments exceed the restart size limit"
        );
        Ok(restart)
    }
}

#[cfg(target_os = "macos")]
mod launcher;
#[cfg(target_os = "macos")]
pub(crate) use launcher::acknowledge;
#[cfg(target_os = "macos")]
pub(crate) use launcher::enabled;
#[cfg(target_os = "macos")]
pub(crate) use launcher::failed_candidate;
#[cfg(target_os = "macos")]
pub use launcher::finish;
#[cfg(target_os = "macos")]
pub use launcher::initialize;
#[cfg(target_os = "macos")]
pub(crate) use launcher::original_executable;
#[cfg(target_os = "macos")]
pub use launcher::request;
#[cfg(target_os = "macos")]
pub(crate) use launcher::resuming;
#[cfg(target_os = "macos")]
pub(crate) use launcher::take_resume_token;
#[cfg(target_os = "macos")]
pub(crate) use launcher::take_session;

#[cfg(not(target_os = "macos"))]
pub(crate) fn resuming() -> bool {
    false
}
