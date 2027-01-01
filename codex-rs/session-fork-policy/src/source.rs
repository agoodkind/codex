//! [ag] Decide whether a fork can use a live chat and which parent settings it inherits.

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    PromoteSideChat,
    SuggestPrompt,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Stored,
    SideChat,
    TryTemporaryChat,
}

pub struct Request {
    pub intent: Intent,
    pub ephemeral: bool,
    pub attached: bool,
    pub exclude_turns: bool,
    pub has_path_or_cutoff: bool,
    pub defer_goal: bool,
}

impl Request {
    pub fn source(self) -> Result<Source, &'static str> {
        match self.intent {
            Intent::PromoteSideChat => {
                if self.ephemeral || self.attached || self.has_path_or_cutoff || self.defer_goal {
                    return Err("Fork a side chat by ID into a standalone saved chat.");
                }
                Ok(Source::SideChat)
            }
            Intent::SuggestPrompt
                if self.ephemeral && self.exclude_turns && !self.has_path_or_cutoff =>
            {
                Ok(Source::TryTemporaryChat)
            }
            _ => Ok(Source::Stored),
        }
    }
}

pub struct ParentModel {
    pub provider: String,
    pub model: Option<String>,
}

impl ParentModel {
    /// A provider override also disables inheritance of the parent's model.
    pub fn inherit(
        &self,
        provider: &mut Option<String>,
        model: &mut Option<String>,
        configured: impl Fn(&str) -> bool,
    ) {
        if self.provider.is_empty() || provider.is_some() || configured("model_provider") {
            return;
        }
        *provider = Some(self.provider.clone());
        if model.is_none() && !configured("model") {
            model.clone_from(&self.model);
        }
    }
}

pub enum History<T> {
    Live(T),
    Prepared(T),
    Stored,
}

impl<T> History<T> {
    pub fn select(live: Option<T>, prepared: impl FnOnce() -> Option<T>) -> Self {
        if let Some(live) = live {
            return Self::Live(live);
        }
        match prepared() {
            Some(prepared) => Self::Prepared(prepared),
            None => Self::Stored,
        }
    }
}

pub fn working_directory<T>(live: Option<T>, saved: impl FnOnce() -> Option<T>) -> Option<T> {
    live.or_else(saved)
}

pub struct Preview<'a> {
    pub saved: Option<&'a str>,
    pub has_cutoff: bool,
    pub paginated: bool,
    pub ephemeral: bool,
}

impl Preview<'_> {
    pub fn inherit(
        self,
        prepared: impl FnOnce() -> Option<String>,
        history: impl FnOnce() -> String,
    ) -> String {
        if self.paginated
            && !self.has_cutoff
            && let Some(preview) = self.saved.filter(|preview| !preview.is_empty())
        {
            return preview.to_owned();
        }
        if let Some(preview) = prepared() {
            return preview;
        }
        if self.paginated || self.ephemeral {
            return history();
        }
        String::new()
    }
}
