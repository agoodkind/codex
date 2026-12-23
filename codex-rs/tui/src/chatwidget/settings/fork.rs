//! [ag] Fork additions to `settings`.

use super::*;

impl ChatWidget {
    pub(crate) fn finish_mode_switch(&mut self, mode: ModeKind, result: color_eyre::Result<()>) {
        let accepted = result.is_ok();
        if self.turn_lifecycle.fork.pending_mode == Some(mode) {
            self.turn_lifecycle.fork.pending_mode = None;
        }
        if let Err(error) = result {
            self.cancel_startup_submission();
            self.add_error_message(format!(
                "Could not switch to {} mode. {error}",
                mode.display_name()
            ));
        } else if self.active_mode_kind() != mode
            && let Some(mask) = collaboration_modes::mask_for_kind(&self.model_catalog, mode)
        {
            self.set_collaboration_mask(mask);
        }
        self.finish_startup_mode_switch(accepted);
        if self.turn_lifecycle.fork.pending_mode.is_none()
            && let Some(mut message) = self.input_queue.pending_plan_message.take()
        {
            if accepted && mode == ModeKind::Plan {
                self.submit_inline_plan(message);
            } else {
                message.prepend_prefix("/plan ");
                self.restore_user_message_to_composer(message);
            }
        }
        self.update_collaboration_mode_indicator();
        self.request_redraw();
    }
}
