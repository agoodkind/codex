use super::ChatWidget;
use super::ThreadItemPayload;
use super::history_cell;
use codex_app_server_protocol::PatchApplyStatus;

impl ChatWidget {
    pub(crate) fn finish_patch_output(&mut self, item: ThreadItemPayload) {
        let ThreadItemPayload::FileChange {
            id,
            changes,
            stdout,
            stderr,
            status,
        } = item
        else {
            return;
        };
        let output = history_cell::patch_output(stdout, stderr);
        let pending = self.transcript.patch_outputs.remove(&id);
        match status {
            PatchApplyStatus::Completed => {
                if let Some(slot) = pending {
                    slot.complete(output);
                    self.request_redraw();
                } else if !changes.is_empty() || !output.is_empty() {
                    self.add_to_history(
                        history_cell::new_patch_event(changes, &self.config.cwd)
                            .with_activity_id(id)
                            .with_output(output),
                    );
                }
            }
            PatchApplyStatus::Failed => {
                self.add_to_history(history_cell::new_patch_apply_failure(output));
            }
            PatchApplyStatus::Declined if !output.is_empty() => {
                self.add_to_history(history_cell::new_info_event(
                    "Patch application declined".to_string(),
                    Some(output),
                ));
            }
            PatchApplyStatus::InProgress | PatchApplyStatus::Declined => {}
        }
    }
}
