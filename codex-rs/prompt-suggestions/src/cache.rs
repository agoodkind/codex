//! A new composer can read the previous result or attach to a request in progress.
use super::SuggestionRequest;
use serde::Deserialize;
use serde::Serialize;
use std::io;
use std::path::Path;
use std::path::PathBuf;
#[derive(Serialize, Deserialize)]
pub struct TurnSuggestion {
    turn_id: Option<String>,
    // The cache stores only automatic results. Manual drafts never overwrite them.
    result: Option<SuggestionResult>,
    #[serde(skip)]
    pending: Option<SuggestionRequest>,
    #[serde(skip)]
    path: Option<PathBuf>,
    // A reattached composer can display a cached result under a new request ID.
    #[serde(skip)]
    request_id: Option<uuid::Uuid>,
}

#[derive(Serialize, Deserialize)]
enum SuggestionResult {
    Ready(String),
    Dismissed,
}

pub enum Start {
    Generate,
    Attach(SuggestionRequest),
    Cached(Option<String>),
    Wait,
}

#[derive(PartialEq, Debug)]
pub enum Finish {
    Ignore,
    Apply,
    Save,
}

impl Drop for TurnSuggestion {
    fn drop(&mut self) {
        if let Some(request) = &self.pending {
            request.cancellation.cancel();
        }
    }
}

impl TurnSuggestion {
    pub fn pending_for(&self, turn_id: Option<&str>) -> Option<SuggestionRequest> {
        self.pending
            .as_ref()
            .filter(|request| {
                !request.manual
                    && self.turn_id.as_deref() == turn_id
                    && !request.cancellation.is_cancelled()
            })
            .cloned()
    }

    pub fn new(request: &SuggestionRequest, path: Option<PathBuf>) -> Self {
        Self {
            turn_id: request.turn_id.clone(),
            result: None,
            pending: None,
            path,
            request_id: None,
        }
    }

    pub fn decode(path: &Path, bytes: &[u8]) -> io::Result<Self> {
        let mut saved: Self = serde_json::from_slice(bytes)?;
        if let Some(SuggestionResult::Ready(text)) = &saved.result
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

    pub fn begin(&mut self, request: &SuggestionRequest) -> Start {
        if self.turn_id != request.turn_id {
            self.turn_id.clone_from(&request.turn_id);
            self.result = None;
            self.request_id = None;
        }
        if !request.manual {
            if let Some(pending) = &self.pending
                && !pending.cancellation.is_cancelled()
                && pending.turn_id == request.turn_id
            {
                if !pending.manual {
                    return Start::Attach(pending.clone());
                }
                return Start::Wait;
            }
            if let Some(result) = &self.result {
                let text = match result {
                    SuggestionResult::Ready(text) => Some(text.clone()),
                    SuggestionResult::Dismissed => None,
                };
                self.request_id = Some(request.id);
                return Start::Cached(text);
            }
        }

        if let Some(previous) = self.pending.replace(request.clone()) {
            previous.cancellation.cancel();
        }
        if !request.manual {
            self.request_id = Some(request.id);
        }

        Start::Generate
    }

    pub fn dismiss(&mut self, request: &SuggestionRequest) -> bool {
        if self.turn_id != request.turn_id || self.request_id != Some(request.id) {
            return false;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id == request.id)
            && let Some(pending) = self.pending.take()
        {
            pending.cancellation.cancel();
        }
        self.result = Some(SuggestionResult::Dismissed);
        true
    }

    pub fn finish(&mut self, request: &SuggestionRequest, text: Option<&str>) -> Finish {
        if self.turn_id != request.turn_id
            || !self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id == request.id)
        {
            return Finish::Ignore;
        }
        self.pending = None;
        if request.cancellation.is_cancelled() {
            return Finish::Ignore;
        }
        if !request.manual
            && let Some(text) = text
        {
            self.result = Some(SuggestionResult::Ready(text.to_owned()));
            return Finish::Save;
        }
        Finish::Apply
    }
}
