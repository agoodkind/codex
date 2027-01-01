use super::ComposerDraftSnapshot;
use crate::chatwidget::ThreadInputState;
use codex_offline_input::Contents;

pub(super) fn contents(draft: &ComposerDraftSnapshot, queued: bool) -> Contents {
    Contents {
        queued,
        text: !draft.text.is_empty(),
        local_images: !draft.local_images.is_empty(),
        remote_images: !draft.remote_image_urls.is_empty(),
        pending_pastes: !draft.pending_pastes.is_empty(),
    }
}

pub(super) fn queue(mut state: ThreadInputState) -> ThreadInputState {
    state.composer = None;
    state.restart_forms.clear();
    state.questions = None;
    state.pending_steers.clear();
    state.user_turn_pending_start = false;
    state.safety_buffering_prompt = None;

    state
}
