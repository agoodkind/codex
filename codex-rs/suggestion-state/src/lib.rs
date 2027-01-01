//! [ag] Coordinate pending requests, saved turn suggestions and composer hints.

mod cache;
mod composer;
#[cfg(test)]
mod tests;

pub use cache::Finish;
pub use cache::Start;
pub use cache::TurnSuggestion;
pub use composer::ComposerHint;
pub use composer::ComposerSuggestions;

/// Clones share the progress and cancellation state of the original request.
pub trait Request: Clone {
    type Id: Copy + Eq;

    fn id(&self) -> Self::Id;
    fn turn_id(&self) -> Option<&str>;
    fn manual(&self) -> bool;
    fn generating(&self) -> bool;
    fn is_cancelled(&self) -> bool;
    fn cancel(&self);
}

pub enum CachePreparation {
    Replace,
    Load,
    Reuse,
}

pub fn prepare_cache(
    manual: bool,
    stash_refresh: impl FnOnce() -> bool,
    load_saved: bool,
) -> CachePreparation {
    if !manual && stash_refresh() {
        CachePreparation::Replace
    } else if load_saved {
        CachePreparation::Load
    } else {
        CachePreparation::Reuse
    }
}
