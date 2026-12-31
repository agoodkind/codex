//! The composer displays a manual draft in place of the automatic result.
use super::Request;

struct PromptSuggestion<R> {
    request: R,
    text: Option<String>,
}

pub struct ComposerSuggestions<R> {
    automatic: Option<PromptSuggestion<R>>,
    manual: Option<Box<PromptSuggestion<R>>>,
}

pub enum ComposerHint<'a> {
    GeneratingTitle,
    GeneratingSuggestion,
    Suggestion(&'a str),
}

impl<R> Default for ComposerSuggestions<R> {
    fn default() -> Self {
        Self {
            automatic: None,
            manual: None,
        }
    }
}

impl<R: Request> ComposerSuggestions<R> {
    pub fn set_prompt_suggestion(&mut self, request: R) {
        if request.manual() {
            if self
                .automatic
                .as_ref()
                .is_some_and(|previous| previous.text.is_none())
            {
                self.clear_prompt_suggestion();
            } else {
                self.cancel_manual_suggestion();
            }
            self.manual = Some(Box::new(PromptSuggestion {
                request,
                text: None,
            }));
            return;
        }
        self.automatic = Some(PromptSuggestion {
            request,
            text: None,
        });
    }

    fn active_suggestion(&self) -> Option<&PromptSuggestion<R>> {
        self.manual
            .as_deref()
            .into_iter()
            .chain(self.automatic.as_ref())
            .find(|suggestion| !suggestion.request.is_cancelled())
    }

    pub fn has_prompt_suggestion(&self) -> bool {
        self.active_suggestion().is_some()
    }

    pub fn has_manual_suggestion(&self) -> bool {
        self.active_suggestion()
            .is_some_and(|suggestion| suggestion.request.manual())
    }

    pub fn cancel_manual_suggestion(&mut self) {
        if let Some(suggestion) = self.manual.take() {
            suggestion.request.cancel();
        }
    }

    pub fn clear_prompt_suggestion(&mut self) {
        self.cancel_manual_suggestion();
        if let Some(suggestion) = self.automatic.take() {
            suggestion.request.cancel();
        }
    }

    pub fn detach_prompt_suggestion(&mut self) {
        self.cancel_manual_suggestion();
        self.automatic = None;
    }

    pub fn pending_manual(&self) -> bool {
        self.manual.is_some()
    }

    pub fn automatic(&self) -> Option<&R> {
        self.automatic
            .as_ref()
            .map(|suggestion| &suggestion.request)
    }

    pub fn automatic_mut(&mut self) -> Option<&mut R> {
        self.automatic
            .as_mut()
            .map(|suggestion| &mut suggestion.request)
    }

    pub fn apply(&mut self, request: &R, text: Option<String>) -> Option<String> {
        if request.manual() {
            if self
                .manual
                .as_deref()
                .is_some_and(|pending| pending.request.id() == request.id())
            {
                self.manual = None;
                if !request.is_cancelled() {
                    return text;
                }
            }
            return None;
        }
        if let Some(suggestion) = &mut self.automatic
            && suggestion.request.id() == request.id()
            && !request.is_cancelled()
        {
            suggestion.text = text;
            if suggestion.text.is_none() {
                self.clear_prompt_suggestion();
            }
        }
        None
    }

    pub fn hint(&self, generating_title: bool, hide_automatic: bool) -> Option<ComposerHint<'_>> {
        if generating_title {
            return Some(ComposerHint::GeneratingTitle);
        }
        let suggestion = self.active_suggestion()?;
        if !suggestion.request.manual() && hide_automatic {
            return None;
        }
        if let Some(text) = suggestion.text.as_deref() {
            return Some(ComposerHint::Suggestion(text));
        }
        suggestion
            .request
            .generating()
            .then_some(ComposerHint::GeneratingSuggestion)
    }
}
