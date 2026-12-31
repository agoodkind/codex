//! [ag] Apply the turn's shell environment to an executor request.

use super::PreparedExecCommand;
use super::UnifiedExecContext;
use codex_exec_server::ExecEnvPolicy;
use codex_protocol::config_types::ShellEnvironmentPolicyInherit;
use codex_protocol::launch_environment::ShellEnvironment;
use codex_protocol::launch_environment::shell::ExecutorExports;
use std::collections::HashMap;

pub(super) fn environment(
    prepared: &PreparedExecCommand,
    context: &UnifiedExecContext,
) -> (HashMap<String, String>, ExecutorExports) {
    let launch = &context.step_context.turn.launch_environment;
    let turn = &prepared.turn_environment;
    let exports = ExecutorExports::select(launch.is_managed(), turn.environment().is_remote());
    let variables = launch.shell_env(turn.shell_environment_policy(), None);
    (variables, exports)
}

/// Prevent executor inheritance from restoring variables a terminal removed.
pub(super) fn complete_exports(
    policy: &ExecEnvPolicy,
    variables: &HashMap<String, String>,
) -> (Option<ExecEnvPolicy>, HashMap<String, String>) {
    let mut policy = policy.clone();
    policy.inherit = ShellEnvironmentPolicyInherit::None;
    policy.r#set.clear();
    (Some(policy), variables.clone())
}
