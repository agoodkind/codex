//! [ag] Read commands in execution order and preserve the summary slot for every shell call.
use super::Arc;
use super::ExecCell;
use super::HistoryCell;
use super::ToolGroup;
use codex_command_results::group::Call;
pub(super) use codex_command_results::group::Checkout;

impl ToolGroup {
    pub(super) fn reconcile(&mut self, cells: &[Arc<dyn HistoryCell>]) {
        let mut slots = self.slots.iter().rev().copied();
        let calls = self
            .members
            .iter()
            .rev()
            .flat_map(|(member, _)| {
                let exec = cells
                    .get(*member)
                    .and_then(|cell| cell.as_any().downcast_ref::<ExecCell>());
                let boundary = exec.is_none().then_some(None);
                let commands = exec
                    .into_iter()
                    .flat_map(ExecCell::iter_calls)
                    .filter(|call| !call.is_user_shell_command())
                    .map(Some);
                boundary.into_iter().chain(commands)
            })
            .map(|call| {
                let call = call?;
                let slot = slots.next().flatten();
                let output = call.output.as_ref()?;
                Some(Call {
                    command: &call.command,
                    cwd: output.activity.cwd.as_deref(),
                    slot,
                    success: output.exit_code == Some(0),
                    output: output.aggregated_output(),
                    branch: output.git_branch.as_deref(),
                })
            });
        self.associations = codex_command_results::group::reconcile(
            &mut self.summary.outcomes,
            self.call_count,
            calls,
            crate::exec_command::strip_bash_lc_and_escape,
        );
    }
}
