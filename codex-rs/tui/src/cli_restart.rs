//! [ag] Preserve a terminal's local input separately from the daemon's live turn.

use crate::chatwidget::RestartInput;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

const MAX_TRANSFER: usize = 64 * 1024 * 1024;

// [ag] Temporary chats have no disk history. Keep their visible turns in the private socket payload.
#[derive(Serialize, Deserialize)]
pub(crate) struct Temporary {
    pub(crate) ticket: uuid::Uuid,
    pub(crate) turns: Vec<codex_app_server_protocol::Turn>,
    pub(crate) events: Vec<Box<codex_app_server_protocol::ServerNotification>>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Side {
    pub(crate) id: ThreadId,
    pub(crate) parent: ThreadId,
    pub(crate) visible: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct VoiceReplay {
    pub(crate) captions:
        HashMap<ThreadId, std::collections::VecDeque<crate::chatwidget::RealtimeTranscriptRecord>>,
    pub(crate) speech:
        HashMap<ThreadId, Vec<(String, codex_app_server_protocol::ThreadItemPayload)>>,
    pub(crate) order: std::collections::VecDeque<ThreadId>,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Transcript {
    pub(crate) detailed: bool,
    pub(crate) position: Option<ReadingPosition>,
    pub(crate) search: Option<Find>,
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
    #[cfg(target_os = "macos")]
    #[serde(default)]
    pub(crate) attachment: Option<crate::chatwidget::VoiceAttachment>,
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
        self.sides
            .iter()
            .find(|side| side.id == self.thread)
            .map_or(self.thread, |side| side.parent)
    }
}

// The launcher retains opaque bytes until the new client acknowledges its first frame.
// Never include draft text, attachments or user paths in exit diagnostics.
#[derive(Clone, Serialize, Deserialize)]
pub struct Restart {
    #[cfg(target_os = "macos")]
    #[serde(default)]
    pub(crate) active_voice: bool,
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    pub(crate) attachment: Option<crate::chatwidget::VoiceAttachment>,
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
    #[cfg(target_os = "macos")]
    pub(crate) fn set_voice_position(
        &mut self,
        position: u64,
    ) -> anyhow::Result<&crate::chatwidget::VoiceAttachment> {
        let mut session: Session = serde_json::from_str(&self.input)?;
        let saved = session
            .attachment
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Missing voice ticket"))?;
        saved.last_caption = position;
        *self = Self::new(self.candidate.clone(), session)?;
        self.attachment
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Missing voice ticket"))
    }

    pub(crate) fn new(candidate: PathBuf, session: Session) -> anyhow::Result<Self> {
        let input = serde_json::to_string(&session)?;
        let restart = Self {
            candidate,
            // Reopen a side chat through its parent, preserving their navigation relationship.
            thread: session.root(),
            #[cfg(target_os = "macos")]
            active_voice: session.attachment.is_some(),
            #[cfg(target_os = "macos")]
            attachment: session.attachment,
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
pub(crate) use launcher::restart_ticket;
#[cfg(target_os = "macos")]
pub(crate) use launcher::resume_media;
#[cfg(target_os = "macos")]
pub(crate) use launcher::resuming;
#[cfg(target_os = "macos")]
pub(crate) use launcher::start_media;
#[cfg(target_os = "macos")]
pub(crate) use launcher::take_resume_token;
#[cfg(target_os = "macos")]
pub(crate) use launcher::take_session;
#[cfg(target_os = "macos")]
pub(crate) use launcher::take_voice;
#[cfg(target_os = "macos")]
pub(crate) use launcher::unfocused;

#[cfg(not(target_os = "macos"))]
pub(crate) fn unfocused() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn resuming() -> bool {
    false
}
