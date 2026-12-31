//! [ag] Adapt title requests to the selected provider and the terminal's title limit.

use super::*;

pub(super) struct TitleTarget {
    pub(super) model: Option<String>,
    pub(super) provider: Option<String>,
}

impl App {
    pub(super) fn title_target(&self, handle: &AppServerRequestHandle) -> Option<TitleTarget> {
        let provider = self
            .chat_widget
            .local_settings
            .tui
            .background
            .provider
            .clone();
        if provider.is_some() && matches!(handle, AppServerRequestHandle::Cloud(_)) {
            tracing::warn!("Configured background providers require a local or remote app server.");
            return None;
        }
        let model = codex_prompt_suggestions::Output::Title.model(
            None,
            self.chat_widget.local_settings.tui.title_model(),
            provider.is_some(),
            self.chat_widget.current_model(),
        );
        Some(TitleTarget {
            model: model.map(str::to_owned),
            provider,
        })
    }
}

pub(in crate::app) fn rename_prompt(current_title: Option<&str>) -> String {
    codex_title_policy::rename_prompt(THREAD_TITLE_MAX_CHARS, current_title)
}

pub(in crate::app) fn review_prompt(current_title: &str) -> String {
    codex_title_policy::review_prompt(THREAD_TITLE_MAX_CHARS, current_title)
}
