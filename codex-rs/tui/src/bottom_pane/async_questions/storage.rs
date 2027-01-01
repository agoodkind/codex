//! [ag] Save pending questions separately from the main draft. Remember handled
//! message IDs even when all questions are closed, to prevent replay on resume.

use super::AsyncQuestions;
use super::QuestionState;
use codex_question_policy::answers;
use std::io;
use std::path::PathBuf;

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
        self.state = QuestionState::default();
        self.expanded = false;
        self.submission = None;
        self.restore_current_draft();
        if let Some(path) = &self.storage {
            let bytes = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(err) => return Err(err),
            };
            let saved: QuestionState = serde_json::from_slice(&bytes)?;
            if !answers::valid_selection(saved.pending.len(), saved.current_idx) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid selected question",
                ));
            }
            self.restore(saved);
        }
        Ok(())
    }

    pub(super) fn persist(&mut self) {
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
