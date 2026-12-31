//! [ag] Associate the turn cache with its local path and validate saved messages.

use super::SuggestionRequest;
pub use codex_suggestion_state::Finish;
use serde::Deserialize;
use serde::Serialize;
use std::io;
use std::path::Path;
use std::path::PathBuf;

#[cfg(test)]
#[path = "cache_tests.rs"]
mod tests;

pub type Start = codex_suggestion_state::Start<SuggestionRequest>;

#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub struct TurnSuggestion {
    state: codex_suggestion_state::TurnSuggestion<SuggestionRequest>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl TurnSuggestion {
    pub fn new(request: &SuggestionRequest, path: Option<PathBuf>) -> Self {
        Self {
            state: codex_suggestion_state::TurnSuggestion::new(request),
            path,
        }
    }

    pub fn decode(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        let mut saved: Self = serde_json::from_slice(bytes)?;
        if let Some(text) = saved.state.ready_text()
            && super::validate_suggestion(text).is_none()
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid saved suggestion",
            ));
        }
        saved.path = Some(path.to_owned());
        Ok(saved)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn pending_for(&self, turn_id: Option<&str>) -> Option<SuggestionRequest> {
        self.state.pending_for(turn_id)
    }

    pub fn begin(&mut self, request: &SuggestionRequest) -> Start {
        self.state.begin(request)
    }

    pub fn dismiss(&mut self, request: &SuggestionRequest) -> bool {
        self.state.dismiss(request)
    }

    pub fn finish(&mut self, request: &SuggestionRequest, text: Option<&str>) -> Finish {
        self.state.finish(request, text)
    }
}
