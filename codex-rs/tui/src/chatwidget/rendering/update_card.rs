use super::*;

// Only the final, size-checked restart snapshot confirms that the CLI saved input.
fn saved() -> bool {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    {
        matches!(
            crate::fork_update::restart_notice(),
            Some(
                crate::cli_restart::RestartNotice::Updating
                    | crate::cli_restart::RestartNotice::Cancellable
            )
        )
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    false
}

impl ChatWidget {
    pub(crate) fn update_card_visible(&self) -> bool {
        saved()
            || (!self.bottom_pane.has_active_view()
                && matches!(
                    self.blocked_thread_view(),
                    Some(BlockedThreadView::ReadOnly(ReadOnlyThread::Updating))
                ))
    }
}

impl BlockedThreadNotice<'_> {
    pub(super) fn update_lines(&self, width: u16) -> Vec<Line<'static>> {
        let (title, message) = if let Some(id) = self.widget.update_timeout {
            (
                "Reconnecting to Codex",
                format!(
                    "The update is taking longer than expected. Codex will keep trying automatically. Press Ctrl+R to retry now. Chat ID: {id}"
                ),
            )
        } else {
            (
                ChatWidget::DAEMON_UPDATE_NOTICE,
                "Codex will reconnect automatically.".to_owned(),
            )
        };
        let mut lines = word_wrap_lines(
            &[Line::from(format!("🔒  {title}").bold())],
            usize::from(width),
        );
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if crate::fork_update::restart_notice()
            == Some(crate::cli_restart::RestartNotice::Cancellable)
        {
            let controls = Line::from(vec![
                "r".fg(crate::style::accent_color()),
                " retry   ".into(),
                "ctrl+esc".fg(crate::style::accent_color()),
                " cancel restart".into(),
            ]);
            let width = usize::from(width);
            if lines.len() == 1 && lines[0].width() + controls.width() + 2 <= width {
                let gap = width - lines[0].width() - controls.width();
                lines[0].spans.push(" ".repeat(gap).into());
                lines[0].spans.extend(controls.spans);
            } else {
                lines.extend(word_wrap_lines(&[controls], width));
            }
        }
        let mut details = Vec::new();
        if saved() {
            details.push(Line::from(
                "Your progress has been saved and will be restored once the update completes."
                    .dim(),
            ));
        }
        details.push(Line::from(message.dim()));
        lines.extend(word_wrap_lines(
            &details,
            RtOptions::new(usize::from(width))
                .initial_indent("    ".into())
                .subsequent_indent("    ".into()),
        ));
        lines
    }
}
