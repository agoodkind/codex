//! [ag] Suggestion requests and chat title history for each backend.

use super::*;

/// Suggestion requests and chat title history for each backend.
#[derive(Default)]
pub(in crate::app) struct SuggestionThreads {
    // Track active and detached suggestion threads by backend.
    /// Ignore late notifications after the server detaches an ephemeral suggestion fork.
    pub(in crate::app) hidden_prompt_threads: VecDeque<ThreadKey>,
    pub(in crate::app) prompt_requests:
        HashMap<ThreadKey, mpsc::UnboundedSender<ServerNotification>>,
    pub(in crate::app) suggestions:
        HashMap<ThreadKey, crate::app::prompt_suggestions::TurnSuggestion>,
    pub(in crate::app) title_history: HashMap<ThreadKey, crate::app::title_review::TitleHistory>,
}
