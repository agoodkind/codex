use super::ChatWidget;
use super::SlashCommand;

#[cfg(test)]
mod tests;

impl ChatWidget {
    pub(crate) fn report_pending_workspace(&mut self, command: &str) {
        self.add_error_message(format!(
            "Try /{command} again after Codex verifies the workspace."
        ));
    }

    pub(super) fn block_workspace_command(&mut self, cmd: SlashCommand, has_args: bool) -> bool {
        use SlashCommand::*;
        use codex_input_dispatch::WorkspaceCommand;

        // An explicit title changes local history. A bare /rename requests a model.
        let command = match cmd {
            Rename => WorkspaceCommand::VerifyWorkspaceWithoutArguments,
            Model | Permissions | ElevateSandbox | AutoReview | Daybreak | Usage | Suggest
            | Recap | Compact | Review | Voice | Goal | Persistent | Side | Btw | MemoryUpdate
            | Apps | Plugins => WorkspaceCommand::VerifyWorkspace,
            _ => WorkspaceCommand::Local,
        };
        let blocked = command.blocked(self.workspace_pending(), has_args);
        if blocked {
            self.report_pending_workspace(cmd.command());
        }
        blocked
    }
}
