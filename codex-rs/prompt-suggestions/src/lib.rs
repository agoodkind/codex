//! [ag] Keep automatic suggestions separate from manual drafts and title generation.
mod cache;
mod composer;

pub use cache::Finish;
pub use cache::Start;
pub use cache::TurnSuggestion;
use codex_protocol::ThreadId;
pub use codex_suggestion_input::AcceptKey;
pub use codex_suggestion_input::RepeatGuard;
pub use codex_suggestion_input::SuggestionKeys;
pub use codex_suggestion_input::mobile_block_owner;
pub use codex_suggestion_policy::Eligibility;
pub use codex_suggestion_policy::Generation;
pub use codex_suggestion_policy::Output;
pub use codex_suggestion_policy::SUGGESTION_TIMEOUT;
pub use codex_suggestion_policy::TurnPhase;
pub use codex_suggestion_policy::background;
pub use codex_suggestion_policy::parse_suggestion;
pub use codex_suggestion_policy::validate_suggestion;
pub use composer::ComposerHint;
pub use composer::ComposerSuggestions;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct SuggestionRequest {
    pub thread_id: ThreadId,
    // A new fork or side chat can inherit context before its first visible turn.
    pub turn_id: Option<String>,
    pub summary: Option<codex_protocol::config_types::ReasoningSummary>,
    pub id: Uuid,
    // The composer must not show progress while the app checks for a saved result.
    pub generating: Arc<AtomicBool>,
    pub cancellation: CancellationToken,
    pub manual: bool,
    pub guidance: Option<String>,
    pub empty_history: bool,
    pub keys: SuggestionKeys,
}

impl codex_suggestion_state::Request for SuggestionRequest {
    type Id = Uuid;

    fn id(&self) -> Uuid {
        self.id
    }

    fn turn_id(&self) -> Option<&str> {
        self.turn_id.as_deref()
    }

    fn manual(&self) -> bool {
        self.manual
    }

    fn generating(&self) -> bool {
        self.generating.load(Ordering::Relaxed)
    }

    fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    fn cancel(&self) {
        self.cancellation.cancel();
    }
}

impl SuggestionRequest {
    pub fn prompt(&self, output_instruction: &str) -> String {
        codex_suggestion_policy::prompt(self.guidance.as_deref(), output_instruction)
    }

    pub fn for_title(
        thread_id: ThreadId,
        turn_id: Option<String>,
        id: uuid::Uuid,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> Self {
        Self {
            thread_id,
            turn_id,
            id,
            cancellation: cancellation.child_token(),
            manual: false,
            guidance: None,
            empty_history: false,
            summary: None,
            generating: Default::default(),
            keys: Default::default(),
        }
    }

    pub fn retarget(&mut self, active: Option<&str>, latest: Option<&str>) {
        self.turn_id = active.or(latest).map(str::to_owned);
        self.empty_history &= self.turn_id.is_none();
    }

    pub fn generation(
        &self,
        temporary_side: bool,
        cloud: bool,
        explicit_provider: bool,
    ) -> Generation {
        Generation::select(
            self.turn_id.as_deref(),
            temporary_side,
            cloud,
            explicit_provider,
        )
    }

    pub fn structured_prompt(&self) -> (String, serde_json::Value) {
        codex_suggestion_policy::structured_prompt(self.guidance.as_deref())
    }
}
