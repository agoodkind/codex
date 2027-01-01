//! [ag] Reserve shortcuts for waiting input before transcript navigation runs.

pub struct QueueKeys {
    pub blocked: bool,
    pub in_room: bool,
    pub disconnected: bool,
    pub overlay: bool,
    pub modal_or_popup: bool,
    pub cloud: bool,
    pub waiting: bool,
}

impl QueueKeys {
    fn available(&self) -> bool {
        !self.blocked
            && !self.in_room
            && !self.disconnected
            && !self.overlay
            && !self.modal_or_popup
    }

    pub fn empty_composer(
        &self,
        escape: bool,
        empty: impl FnOnce() -> bool,
        can_edit: impl FnOnce() -> bool,
    ) -> bool {
        if !self.available() || !empty() {
            return false;
        }
        if escape {
            can_edit()
        } else {
            !self.cloud && self.waiting
        }
    }

    pub fn submit_when_idle(&self, running: bool, send_key: bool) -> bool {
        self.available() && !self.cloud && !running && self.waiting && send_key
    }
}

#[cfg(test)]
mod tests;
