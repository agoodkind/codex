use super::ChatWidget;
use super::ThreadItemPayload;
use super::history_cell;
use policy::PatchRow;

mod policy; // [ag]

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
        match PatchRow::select(status, pending, !changes.is_empty(), !output.is_empty()) {
            PatchRow::Update(slot) => {
                slot.complete(output);
                self.request_redraw();
            }
            PatchRow::Insert => {
                self.add_to_history(
                    history_cell::new_patch_event(changes, &self.config.cwd)
                        .with_activity_id(id)
                        .with_output(output),
                );
            }
            PatchRow::Failure => {
                self.add_to_history(history_cell::new_patch_apply_failure(output));
            }
            PatchRow::Declined => {
                self.add_to_history(history_cell::new_info_event(
                    "Patch application declined".to_string(),
                    Some(output),
                ));
            }
            PatchRow::Ignore => {}
        }
    }
}
