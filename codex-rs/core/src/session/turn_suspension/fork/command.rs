//! [ag] Preserve an initial local command proposal before the first sandbox attempt.

use super::Session;
use super::TurnContext;
use super::question::PendingAction;
use super::question::PendingQuestion;
use super::question::ReviewPolicy;
use crate::CodexThread;
use crate::session::step_context::StepContext;
use crate::shell::Shell;
use crate::shell::ShellInvocation;
use crate::tools::handlers::EffectiveAdditionalPermissions;
use crate::tools::handlers::unified_exec::ResolvedCommand;
use crate::tools::handlers::unified_exec::preparation::PreparedExecCommand;
use crate::tools::runtimes::unified_exec::UnifiedExecRequest;
use crate::tools::sandboxing::ExecApprovalRequirement;
use crate::tools::sandboxing::ToolCtx;
use crate::tools::sandboxing::ToolError;
use crate::unified_exec::ExecCommandRequest;
use crate::unified_exec::UnifiedExecContext;
use codex_protocol::approvals::ExecApprovalKind;
use codex_protocol::approvals::ExecApprovalRequestEvent;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::launch_environment::ShellEnvironment;
use codex_protocol::models::SandboxPermissions;
use codex_protocol::protocol::HookEventName;
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub struct Launch {
    call: String,
    command: Vec<String>,
    shell: Shell,
    variables: std::collections::HashMap<String, String>,
    script: String,
    justification: Option<String>,
    prefix_rule: Option<Vec<String>>,
    yield_time_ms: u64,
    max_output_tokens: Option<usize>,
}

struct Resuming {
    question: PendingQuestion,
    accepted: AtomicBool,
}

pub(crate) fn resuming(turn: &TurnContext, call: &str) -> bool {
    turn.extension_data
        .get::<Resuming>()
        .is_some_and(|state| state.question.call_id == call)
}

// [ag] A hook can produce side effects. Its call cannot be repeated after transfer.
fn has_tool_hooks(session: &Session, step: &StepContext) -> bool {
    let sources =
        crate::hook_environment_executor::environment_hook_sources(&step.environments, &[]);
    session
        .hooks()
        .list_with_environment_hooks(sources)
        .hooks
        .iter()
        .any(|hook| {
            hook.enabled
                && matches!(
                    hook.event_name,
                    HookEventName::PreToolUse
                        | HookEventName::PermissionRequest
                        | HookEventName::PostToolUse
                )
        })
}

pub(crate) fn prepare(request: &UnifiedExecRequest<'_>, ctx: &ToolCtx) {
    let prepared = request.prepared;
    let environment = &prepared.turn_environment;
    let turn = &ctx.step_context.turn;
    if !matches!(
        request.exec_approval_requirement,
        ExecApprovalRequirement::NeedsApproval { .. }
    ) || request.network.is_some()
        || request.shell_snapshot.is_some()
        || environment.environment().is_remote()
        || environment.config().network_policy.is_some()
        || prepared.permissions.permissions_preapproved
        || prepared.permissions.additional_permissions.is_some()
        || prepared.permissions.sandbox_permissions != SandboxPermissions::RequireEscalated
        || prepared.completion_timeout.is_some()
        || prepared.tty
        || prepared.resolved.shell.use_login_shell
        || prepared.cwd != *environment.cwd()
        || turn.session_source.is_non_root_agent()
        || has_tool_hooks(&ctx.session, &ctx.step_context)
    {
        return;
    }
    let proposal = Launch {
        call: ctx.call_id.clone(),
        command: prepared.resolved.command.clone(),
        shell: prepared.resolved.shell.shell.clone(),
        variables: turn
            .launch_environment
            .shell_env(environment.shell_environment_policy(), None),
        script: prepared.hook_command.clone(),
        justification: prepared.justification.clone(),
        prefix_rule: prepared.prefix_rule.clone(),
        yield_time_ms: prepared.yield_time_ms,
        max_output_tokens: prepared.max_output_tokens,
    };
    turn.extension_data.insert((
        proposal,
        ReviewPolicy::from_step(&ctx.step_context, environment),
    ));
}

pub(in crate::session) fn bind(
    turn: &TurnContext,
    request: &mut ExecApprovalRequestEvent,
) -> Result<Option<PendingQuestion>, ()> {
    let restoring = turn.extension_data.get::<Resuming>();
    let Some(prepared) = turn.extension_data.remove::<(Launch, ReviewPolicy)>() else {
        return if restoring.is_some() {
            Err(())
        } else {
            Ok(None)
        };
    };
    let (launch, policy) = prepared.as_ref();
    if launch.call != request.call_id
        || launch.command != request.command
        || request.kind != ExecApprovalKind::Command
        || request.approval_id.is_some()
        || request.network_approval_context.is_some()
        || request.additional_permissions.is_some()
    {
        return if restoring.is_some() {
            Err(())
        } else {
            Ok(None)
        };
    }
    if let Some(restoring) = restoring {
        let PendingAction::Command { command, .. } = &restoring.question.action else {
            return Err(());
        };
        request.started_at_ms = command.started_at_ms;
        if serde_json::to_value(&*request).map_err(|_| ())?
            != serde_json::to_value(command).map_err(|_| ())?
        {
            return Err(());
        }
        return Ok(Some(restoring.question.clone()));
    }
    Ok(Some(PendingQuestion {
        id: Uuid::new_v4(),
        turn_id: request.turn_id.clone(),
        call_id: request.call_id.clone(),
        action: PendingAction::Command {
            command: Box::new(request.clone()),
            policy: Box::new(policy.clone()),
            launch: Box::new(launch.clone()),
        },
    }))
}

pub(in crate::session) fn accepted(turn: &TurnContext, call: &str) {
    if let Some(state) = turn.extension_data.get::<Resuming>()
        && state.question.call_id == call
    {
        state.accepted.store(true, Ordering::Release);
    }
}

// A changed policy, an automatic approval or a retry must never launch the saved proposal.
pub(crate) async fn before_launch(
    request: &UnifiedExecRequest<'_>,
    ctx: &ToolCtx,
) -> Result<(), ToolError> {
    let turn = &ctx.step_context.turn;
    turn.extension_data.remove::<(Launch, ReviewPolicy)>();
    let Some(state) = turn.extension_data.get::<Resuming>() else {
        return Ok(());
    };
    let prepared = request.prepared;
    let valid = state.question.call_id == ctx.call_id
        && state.accepted.swap(false, Ordering::AcqRel)
        && state.question.check_policy(&ctx.session, turn)
        && !has_tool_hooks(&ctx.session, &ctx.step_context)
        && request.network.is_none()
        && request.shell_snapshot.is_none()
        && matches!(
            request.exec_approval_requirement,
            ExecApprovalRequirement::NeedsApproval { .. }
        )
        && request.exec_approval_requirement
            == prepared
                .approval_requirement(&ctx.session, &ctx.step_context)
                .await;
    if !valid {
        return Err(ToolError::Rejected(
            "The original command approval is no longer valid".into(),
        ));
    }
    Ok(())
}

#[derive(Default)]
pub(in crate::session) struct Retired(pub CancellationToken);

impl CodexThread {
    pub async fn pending_command_review(
        &self,
        turn_id: &str,
        call_id: &str,
    ) -> Option<(Uuid, CancellationToken)> {
        let active = self.session.active_turn.lock().await;
        let context = &active.as_ref()?.task.as_ref()?.turn_context;
        let question = context.extension_data.get::<PendingQuestion>()?;
        if question.turn_id != turn_id
            || question.call_id != call_id
            || !matches!(question.action, PendingAction::Command { .. })
        {
            return None;
        }
        Some((
            question.id,
            context
                .extension_data
                .get_or_init(Retired::default)
                .0
                .clone(),
        ))
    }
}

pub(super) async fn restore(
    session: &Arc<Session>,
    turn: &Arc<TurnContext>,
    cancel: &CancellationToken,
    question: &PendingQuestion,
    launch: &Launch,
) -> CodexResult<String> {
    let step = session
        .capture_step_context(Arc::clone(turn), cancel)
        .await?;
    let environment = step
        .environments
        .single_local_environment()
        .cloned()
        .ok_or(CodexErr::TurnAborted)?;
    if !question.check_policy(session, turn)
        || launch.command != launch.shell.derive_exec_args(&launch.script, false)
        || launch.variables
            != turn
                .launch_environment
                .shell_env(environment.shell_environment_policy(), None)
        || turn.network_for(environment.permission_profile()).is_some()
        || environment.config().network_policy.is_some()
        || has_tool_hooks(session, &step)
    {
        return Err(CodexErr::Fatal(
            "Cannot restore the original command approval".into(),
        ));
    }
    let prepared = PreparedExecCommand {
        cwd: environment.cwd().clone(),
        turn_environment: environment,
        resolved: ResolvedCommand {
            command: launch.command.clone(),
            shell: ShellInvocation {
                shell: launch.shell.clone(),
                use_login_shell: false,
            },
        },
        permissions: EffectiveAdditionalPermissions {
            sandbox_permissions: SandboxPermissions::RequireEscalated,
            additional_permissions: None,
            permissions_preapproved: false,
        },
        hook_command: launch.script.clone(),
        justification: launch.justification.clone(),
        prefix_rule: launch.prefix_rule.clone(),
        tty: false,
        yield_time_ms: launch.yield_time_ms,
        max_output_tokens: launch.max_output_tokens,
        completion_timeout: None,
    };
    if !matches!(
        prepared.approval_requirement(session, &step).await,
        ExecApprovalRequirement::NeedsApproval { .. }
    ) {
        return Err(CodexErr::Fatal(
            "The original command now requires a different policy decision".into(),
        ));
    }
    let manager = &session.services.unified_exec_manager;
    let context = UnifiedExecContext::new(
        Arc::clone(session),
        step,
        cancel.clone(),
        question.call_id.clone(),
    );
    let request = ExecCommandRequest {
        prepared,
        reservation: manager.reserve_process_id().await,
        network: None,
    };
    turn.extension_data.insert(Resuming {
        question: question.clone(),
        accepted: AtomicBool::new(false),
    });
    let result = manager.exec_command(request, &context).await;
    turn.extension_data.remove::<Resuming>();
    match result {
        Ok(output) => Ok(output.response_text()),
        Err(_) if cancel.is_cancelled() => Err(CodexErr::TurnAborted),
        Err(err) => Ok(format!("exec_command failed: {err:?}")),
    }
}
