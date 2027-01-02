use super::*;

impl Updates {
    // The first snapshot confirms that input fits. Capture fresh turn state before exit.
    pub(in crate::app) fn open_window(&mut self, app: &mut App) {
        self.cancel_until = Some(Instant::now() + std::time::Duration::from_secs(3));
        notice(app, Some(RestartNotice::Cancellable));
        app.chat_widget.request_redraw();
    }

    pub(in crate::app) fn finish_window(&mut self, app: &App) -> bool {
        if self.cancel_until.take().is_none() {
            return false;
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        crate::fork_update::set_restart_notice(None);
        app.chat_widget.request_redraw();
        true
    }

    pub(in crate::app) fn control_input(&mut self, app: &mut App, event: &TuiEvent) -> bool {
        if self.cancel_until.is_none() {
            if let Some(consumed) = self.coordinated.input(app, event) {
                return consumed;
            }
            return self.input(event);
        }
        let TuiEvent::Key(key) = event else {
            return matches!(event, TuiEvent::Paste(_));
        };
        if key.kind != KeyEventKind::Press {
            return true;
        }
        let retry = matches!(key.code, KeyCode::Char('r' | 'R'))
            && KeyModifiers::SHIFT.contains(key.modifiers);
        if retry || (key.code == KeyCode::Esc && key.modifiers == KeyModifiers::CONTROL) {
            self.finish_window(app);
            self.countdown = None;
            self.wake = None;
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            crate::fork_update::defer_completion(false);
            if retry {
                self.request(app);
            } else {
                self.coordinated.cancel_cli(app);
            }
            return true;
        }
        !matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
    }
}
