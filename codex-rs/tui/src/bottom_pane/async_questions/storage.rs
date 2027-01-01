//! [ag] Save pending questions separately from the main draft. Remember handled
//! message IDs even when all questions are closed, to prevent replay on resume.

use super::AsyncQuestions;
use super::PendingQuestion;
use super::QuestionState;
use codex_question_policy::answers;
use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

const VERSION: u32 = 1;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Record {
    #[serde(default)]
    version: u32,
    pending: Vec<PendingQuestion>,
    #[serde(default)]
    current_idx: serde_json::Value,
    #[serde(default)]
    expanded: serde_json::Value,
    seen_ids: HashSet<String>,
    async_turn_id: Option<String>,
    async_turn_started_at: Option<i64>,
    answered_ids: HashSet<String>,
    completed_turn: Option<String>,
}

impl From<QuestionState> for Record {
    fn from(state: QuestionState) -> Self {
        Self {
            version: VERSION,
            pending: state.pending,
            current_idx: state.current_idx.into(),
            expanded: state.expanded.into(),
            seen_ids: state.seen_ids,
            async_turn_id: state.async_turn_id,
            async_turn_started_at: state.async_turn_started_at,
            answered_ids: state.answered_ids,
            completed_turn: state.completed_turn,
        }
    }
}

impl TryFrom<Record> for QuestionState {
    type Error = &'static str;

    fn try_from(record: Record) -> Result<Self, Self::Error> {
        if record.version > VERSION {
            return Err("Codex cannot read this saved question version");
        }
        let selected = record
            .current_idx
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .filter(|index| answers::valid_selection(record.pending.len(), *index));
        let expanded = record.expanded.as_bool();
        if selected.is_none() || expanded.is_none() {
            tracing::warn!(
                "Codex could not restore the question view. Review the saved answers before submitting."
            );
        }
        Ok(Self {
            pending: record.pending,
            current_idx: selected.unwrap_or_default(),
            expanded: selected.is_some() && expanded == Some(true),
            seen_ids: record.seen_ids,
            async_turn_id: record.async_turn_id,
            async_turn_started_at: record.async_turn_started_at,
            answered_ids: record.answered_ids,
            completed_turn: record.completed_turn,
        })
    }
}

impl AsyncQuestions {
    pub(crate) fn save_pending_answer(&mut self) {
        if !self.state.pending.is_empty() {
            self.save_current_draft();
            self.persist();
        }
    }

    pub(crate) fn bind_storage(&mut self, path: Option<PathBuf>) -> io::Result<()> {
        if self.storage == path {
            return Ok(());
        }
        self.save_current_draft();
        self.persist();
        self.storage = path;
        self.storage_blocked = true;
        self.state = QuestionState::default();
        self.expanded = false;
        self.submission = None;
        self.restore_current_draft();
        // Enable writes only after reading the previous answers successfully.
        // Otherwise a replay or Drop could overwrite an unreadable draft.
        if let Some(file) = &self.storage {
            match std::fs::read(file) {
                Ok(bytes) => self.restore(serde_json::from_slice(&bytes)?),
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        self.storage_blocked = false;
        Ok(())
    }

    pub(super) fn persist(&mut self) {
        if self.storage_blocked {
            return;
        }
        let Some(path) = &self.storage else { return };
        if !answers::should_save(&self.state.seen_ids, &self.state.answered_ids) {
            return;
        }
        self.state.expanded = self.expanded;
        let write = || -> io::Result<()> {
            let directory = path.parent().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Missing question directory")
            })?;
            std::fs::create_dir_all(directory)?;
            let mut file = tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(&mut file, &self.state)?;
            file.persist(path)?;
            Ok(())
        };
        if let Err(error) = write() {
            tracing::warn!(%error, "Could not save questions for resume");
            self.composer.show_footer_flash(
                "Could not save questions for resume".into(),
                std::time::Duration::from_secs(5),
            );
        }
    }
}

impl Drop for AsyncQuestions {
    fn drop(&mut self) {
        if self.storage.is_some() && !self.state.pending.is_empty() {
            self.save_current_draft();
            self.persist();
        }
    }
}
