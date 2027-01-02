//! [ag] Preserve a terminal's local input separately from the daemon's live turn.

use crate::chatwidget::RestartInput;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RestartNotice {
    Header(String),
    Countdown(u64),
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    DaemonCountdown(u64),
    Waiting,
    Cancellable,
    Updating,
    Restarting,
    Preparing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum RestartKind {
    #[default]
    Update,
    Manual,
}

impl From<&str> for RestartNotice {
    fn from(text: &str) -> Self {
        Self::Header(text.to_owned())
    }
}

const MAX_TRANSFER: usize = 64 * 1024 * 1024;

// [ag] Temporary chats have no disk history. Keep their visible turns in the private socket payload.
#[derive(Serialize, Deserialize)]
pub(crate) struct Temporary {
    pub(crate) ticket: uuid::Uuid,
    pub(crate) turns: Vec<codex_app_server_protocol::Turn>,
    pub(crate) events: Vec<codex_app_server_protocol::ServerNotification>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Side {
    pub(crate) id: ThreadId,
    pub(crate) parent: ThreadId,
    pub(crate) visible: bool,
}

// [ag] A fork can finish after the CLI stops listening. Never create it a second time automatically.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum SideDraft {
    Opening {
        id: ThreadId,
        message: crate::chatwidget::UserMessage,
    },
    Creating {
        parent: ThreadId,
        message: Option<crate::chatwidget::UserMessage>,
        failure: String,
        cleanup: Option<ThreadId>,
    },
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct VoiceReplay {
    pub(crate) captions:
        HashMap<ThreadId, std::collections::VecDeque<crate::chatwidget::RealtimeTranscriptRecord>>,
    pub(crate) speech:
        HashMap<ThreadId, Vec<(String, codex_app_server_protocol::ThreadItemPayload)>>,
    pub(crate) order: std::collections::VecDeque<ThreadId>,
}

mod transcript; // [ag] Decode saved transcript preferences independently of input.

#[derive(Default)]
pub(crate) struct Transcript {
    pub(crate) detailed: bool,
    pub(crate) position: Option<ReadingPosition>,
    pub(crate) search: Option<Find>,
    pub(crate) unreadable: Option<serde_json::Value>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ReadingPosition {
    pub(crate) activity: Option<String>,
    pub(crate) lines: Vec<String>,
    pub(crate) index: usize,
    pub(crate) offset: usize,
    pub(crate) row_bias: isize,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Find {
    pub(crate) query: String,
    pub(crate) cursor: usize,
    pub(crate) editing: bool,
    pub(crate) selected: Option<ReadingPosition>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    #[serde(default)]
    pub(crate) previous_version: Option<String>,
    #[serde(default)]
    pub(crate) restart_started_ms: Option<u64>,
    #[serde(default)]
    pub(crate) interrupted_turn: Option<String>,
    #[serde(default)]
    pub(crate) keep_screen: bool,
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    #[serde(default)]
    pub(crate) task_tool_token: Option<uuid::Uuid>,
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    #[serde(default)]
    pub(crate) task_tool_callers: HashMap<String, ThreadId>,
    #[serde(default)]
    pub(crate) recovery_turns: HashMap<ThreadId, String>,
    #[serde(default)]
    pub(crate) voice_ended: bool,
    #[serde(default)]
    pub(crate) transcript: Transcript,
    #[serde(default)]
    pub(crate) chooser: Option<(bool, Option<ThreadId>)>,
    #[serde(default)]
    pub(crate) unfocused: bool,
    #[serde(default)]
    pub(crate) voice: VoiceReplay,
    #[serde(default)]
    pub(crate) temporary: HashMap<ThreadId, Temporary>,
    #[serde(default)]
    pub(crate) sides: Vec<Side>,
    pub(crate) thread: ThreadId,
    pub(crate) input: RestartInput,
    #[serde(default)]
    pub(crate) resume_token: Option<String>,
    pub(crate) parked: HashMap<ThreadId, RestartInput>,
    pub(crate) home: PathBuf,
    pub(crate) cwd: PathBuf,
    pub(crate) inline: bool,
}

impl Session {
    pub(crate) fn root(&self) -> ThreadId {
        codex_restart_policy::root_thread(
            self.thread,
            self.sides.iter().map(|side| (side.id, side.parent)),
        )
    }
}

// The launcher retains opaque bytes until the new client acknowledges its first frame.
// Never include draft text, attachments or user paths in exit diagnostics.
#[derive(Clone, Serialize, Deserialize)]
pub struct Restart {
    #[serde(default)]
    pub(crate) kind: RestartKind,
    #[serde(default)]
    pub(crate) keep_screen: bool,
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
    pub(crate) fn new(
        candidate: PathBuf,
        session: Session,
        kind: RestartKind,
    ) -> anyhow::Result<Self> {
        let input = serde_json::to_string(&session)?;
        let restart = Self {
            kind,
            keep_screen: session.keep_screen,
            candidate,
            // Reopen a side chat through its parent, preserving their navigation relationship.
            thread: session.root(),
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

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod launcher;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::acknowledge;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::enabled;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::failed_candidate;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::inherits_screen;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn inherits_screen() -> bool {
    false
}
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub use launcher::finish;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub use launcher::initialize;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::original_executable;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub use launcher::request;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::restart_ticket;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::restart_turns;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::resuming;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::take_resume_token;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::take_session;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::take_voice;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::task_tool_token;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use launcher::unfocused;

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn unfocused() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub(crate) fn resuming() -> bool {
    false
}
