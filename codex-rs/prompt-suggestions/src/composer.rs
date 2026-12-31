//! [ag] Connect the composer state to the terminal's request handles.
pub use codex_suggestion_state::ComposerHint;

pub type ComposerSuggestions =
    codex_suggestion_state::ComposerSuggestions<super::SuggestionRequest>;
