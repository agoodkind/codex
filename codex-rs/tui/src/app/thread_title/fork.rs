//! [ag] Adapt title requests to the selected provider and the terminal's title limit.

use super::*;

pub(super) struct TitleTarget {
    pub(super) model: Option<String>,
    pub(super) provider: Option<String>,
}

impl App {
    pub(super) fn title_target(&self, handle: &AppServerRequestHandle) -> Option<TitleTarget> {
        let (provider, model) = self.chat_widget.local_settings.tui.title_target();
        if provider.is_some() && matches!(handle, AppServerRequestHandle::Cloud(_)) {
            tracing::warn!("Configured background providers require a local or remote app server.");
            return None;
        }
        Some(TitleTarget {
            model: model.map(str::to_owned),
            provider: provider.map(str::to_owned),
        })
    }
}

pub(in crate::app) fn rename_prompt(current_title: Option<&str>) -> String {
    codex_title_policy::rename_prompt(THREAD_TITLE_MAX_CHARS, current_title)
}

pub(in crate::app) fn review_prompt(current_title: &str) -> String {
    codex_title_policy::review_prompt(THREAD_TITLE_MAX_CHARS, current_title)
}
