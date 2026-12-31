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
        // [ag] The server's update notice takes precedence over the CLI build status.
        if self
            .update_status
            .as_ref()
            .is_some_and(crate::app_event_sender::HeaderUpdateStatus::in_progress)
        {
            return None;
        }
        let status = self.fork_status.as_ref()?;
        // [ag] A pending CLI restart takes precedence over the build links.
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(crate::cli_restart::RestartNotice::Header(notice)) =
            crate::fork_update::restart_notice()
        {
            return Some(HyperlinkLine::new(notice.dim().into()));
        }
        let mut line = HyperlinkLine::default();
        let status = status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if crate::fork_update::is_local_result(&status.notice) {
            return None;
        }
        status.write_header(&crate::status::update_palette(), &mut |span, url| {
            line.push_span(span, url)
        });
        Some(line)
    }
}
