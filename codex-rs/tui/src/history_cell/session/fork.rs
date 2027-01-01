//! [ag] Fork additions to `session`.

use super::*;

pub(crate) use codex_status_format::ForkNotice;
pub(crate) use codex_status_format::ForkStatus;

impl SessionInfoCell {
    // [ag] Refresh the existing header when this conversation changes servers.
    pub(crate) fn set_update_status(
        &mut self,
        status: crate::app_event_sender::HeaderUpdateStatus,
    ) {
        if let Some(header) = self
            .0
            .parts
            .iter_mut()
            .find_map(|cell| cell.as_any_mut().downcast_mut::<SessionHeaderHistoryCell>())
        {
            header.update_status = Some(status);
        }
    }
}

impl SessionHeaderHistoryCell {
    // [ag] Read a single update message for each header render.
    pub(in crate::history_cell) fn update_line(&self) -> Option<HyperlinkLine> {
        use codex_status_format::SessionHeaderUpdate;

        let server_updating = self
            .update_status
            .as_ref()
            .is_some_and(crate::app_event_sender::HeaderUpdateStatus::in_progress);
        let status = self.fork_status.as_ref()?;
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        let restart = (!server_updating)
            .then(crate::fork_update::restart_notice)
            .flatten()
            .and_then(|notice| match notice {
                crate::cli_restart::RestartNotice::Header(text) => Some(text),
                _ => None,
            });
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let restart: Option<String> = None;
        match codex_status_format::session_header_update(server_updating, restart.is_some(), true) {
            SessionHeaderUpdate::Hidden => return None,
            SessionHeaderUpdate::Restart => {
                return restart.map(|text| HyperlinkLine::new(text.dim().into()));
            }
            SessionHeaderUpdate::Release => {}
        }
        let mut line = HyperlinkLine::default();
        let status = status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if status.notice.is_local_result() {
            return None;
        }
        status.write_header(&crate::status::update_palette(), &mut |span, url| {
            line.push_span(span, url)
        });
        Some(line)
    }
}
