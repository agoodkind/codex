//! A new composer can read the previous result or attach to a request in progress.
use super::Request;
use serde::Deserialize;
use serde::Serialize;

// Only the turn ID and result persist. Restoring them never constructs a request.
#[derive(Serialize, Deserialize)]
enum Format {
    #[serde(rename = "v1")]
    V1,
}

#[derive(Serialize, Deserialize)]
struct SavedSuggestion {
    // Keep legacy records byte-compatible when reattaching a composer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<Format>,
    turn_id: Option<String>,
    // The cache stores only automatic results. Manual drafts never overwrite them.
    result: Option<SuggestionResult>,
}

#[derive(Serialize, Deserialize)]
#[serde(transparent, bound(deserialize = ""))]
pub struct TurnSuggestion<R: Request> {
    saved: SavedSuggestion,
    #[serde(skip)]
    pending: Option<R>,
    // A reattached composer can display a cached result under a new request ID.
    #[serde(skip)]
    request_id: Option<R::Id>,
}

#[derive(Serialize, Deserialize)]
enum SuggestionResult {
    Ready(String),
    Dismissed,
}

pub enum Start<R> {
    Generate,
    Attach(R),
    Cached(Option<String>),
    Wait,
}

#[derive(PartialEq, Debug)]
pub enum Finish {
    Ignore,
    Apply,
    Save,
}

impl<R: Request> Drop for TurnSuggestion<R> {
    fn drop(&mut self) {
        if let Some(request) = &self.pending {
            request.cancel();
        }
    }
}

impl<R: Request> TurnSuggestion<R> {
    pub fn pending_for(&self, turn_id: Option<&str>) -> Option<R> {
        self.pending
            .as_ref()
            .filter(|request| {
                !request.manual()
                    && self.saved.turn_id.as_deref() == turn_id
                    && !request.is_cancelled()
            })
            .cloned()
    }

    pub fn new(request: &R) -> Self {
        Self {
            saved: SavedSuggestion {
                version: Some(Format::V1),
                turn_id: request.turn_id().map(str::to_owned),
                result: None,
            },
            pending: None,
            request_id: None,
        }
    }

    pub fn ready_text(&self) -> Option<&str> {
        match &self.saved.result {
            Some(SuggestionResult::Ready(text)) => Some(text),
            Some(SuggestionResult::Dismissed) | None => None,
        }
    }

    pub fn begin(&mut self, request: &R) -> Start<R> {
        if self.saved.turn_id.as_deref() != request.turn_id() {
            self.saved.turn_id = request.turn_id().map(str::to_owned);
            self.saved.result = None;
            self.request_id = None;
        }
        if !request.manual() {
            if let Some(pending) = &self.pending
                && !pending.is_cancelled()
                && pending.turn_id() == request.turn_id()
            {
                if !pending.manual() {
                    return Start::Attach(pending.clone());
                }
                return Start::Wait;
            }
            if self.saved.result.is_some() {
                self.request_id = Some(request.id());
                return Start::Cached(self.ready_text().map(str::to_owned));
            }
        }

        if let Some(previous) = self.pending.replace(request.clone()) {
            previous.cancel();
        }
        if !request.manual() {
            self.request_id = Some(request.id());
        }

        Start::Generate
    }

    pub fn dismiss(&mut self, request: &R) -> bool {
        if self.saved.turn_id.as_deref() != request.turn_id()
            || self.request_id != Some(request.id())
        {
            return false;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id() == request.id())
            && let Some(pending) = self.pending.take()
        {
            pending.cancel();
        }
        self.saved.result = Some(SuggestionResult::Dismissed);
        true
    }

    pub fn finish(&mut self, request: &R, text: Option<&str>) -> Finish {
        if self.saved.turn_id.as_deref() != request.turn_id()
            || !self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id() == request.id())
        {
            return Finish::Ignore;
        }
        self.pending = None;
        if request.is_cancelled() {
            return Finish::Ignore;
        }
        if !request.manual()
            && let Some(text) = text
        {
            self.saved.result = Some(SuggestionResult::Ready(text.to_owned()));
            return Finish::Save;
        }
        Finish::Apply
    }
}
