#[derive(Debug, PartialEq, Eq)]
pub enum Access {
    SignInRequired,
    Current,
    Reset,
}

pub fn access(revoked: bool, current_catalog: impl FnOnce() -> bool) -> Access {
    if revoked {
        Access::SignInRequired
    } else if current_catalog() {
        Access::Current
    } else {
        Access::Reset
    }
}

pub fn needs_preview(selecting: bool, cached: bool, previewing: bool) -> bool {
    !selecting && !cached && !previewing
}

pub fn verify_saved_login(retained_view: bool, saved_input: bool, attached: bool) -> bool {
    retained_view || saved_input || attached
}

pub fn selection_target<Key>(
    editing: Option<Key>,
    forking: bool,
    editor_closed: bool,
) -> Option<Key> {
    editing.filter(|_| !forking && editor_closed)
}

/// A reply can release queued input only for the editor that still owns the request.
pub fn confirm_selection(editing: bool, selecting: bool) -> bool {
    editing && selecting
}

pub fn cancel_submission(pending: bool, selected_backend: bool) -> bool {
    pending && selected_backend
}
