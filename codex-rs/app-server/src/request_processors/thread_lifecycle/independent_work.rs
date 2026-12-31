use super::*;
use crate::outgoing_message::ThreadScopedOutgoingMessageSender;
use codex_core::TurnInput;
use codex_core::TurnInputRequest;
use codex_core::TurnInputSubmission;
use codex_core::TurnStartOptions;
use codex_core::context::ContextualUserFragment;
use codex_core::context::InternalContextSource;
use codex_core::context::InternalModelContextFragment;
use codex_protocol::protocol::CodexErrorInfo;
use codex_protocol::protocol::TurnCompleteEvent;
use codex_rollout::RolloutItem;

const TRIGGER: &str = "independent_work";

#[cfg(test)]
mod tests;

const INSTRUCTION: &str = "OpenAI stopped the previous turn for cybersecurity safety. Respect that refusal. Do not retry, rephrase, reconstruct, or complete the refused work or anything that depends on it. Use the saved results to identify only clearly separate, permitted work the user already requested. Skip uncertain tasks. If no independent task remains, stop without calling tools. Otherwise complete only those separate tasks and state what remains paused.";

pub(super) async fn candidate(
    msg: &EventMsg,
    state: &Arc<tokio::sync::Mutex<crate::thread_state::ThreadState>>,
    outgoing: &OutgoingMessageSender,
    id: ThreadId,
) -> Option<TurnCompleteEvent> {
    let EventMsg::TurnComplete(done) = msg else {
        return None;
    };
    if done.error.as_ref()?.codex_error_info != Some(CodexErrorInfo::CyberPolicy)
        || !state.lock().await.pending_interrupts.is_empty()
        || !outgoing.pending_requests_for_thread(id).await.is_empty()
    {
        return None;
    }
    Some(done.clone())
}

// The original turn and its update recoveries share a root. A follow-up consumes
// that root's opportunity even if an update later interrupts the follow-up.
fn eligible(history: &[RolloutItem], root: &str, previous: &str) -> bool {
    let mut latest = None;
    let mut found_user = false;
    for item in history {
        if let Some(EventMsg::TurnStarted(start)) = item.event_msg() {
            latest = Some(start.turn_id.as_str());
            if start.root_turn_id.as_deref() != Some(root) {
                continue;
            }
            match start
                .turn_attribution
                .as_ref()
                .and_then(|a| a.turn_trigger.as_deref())
            {
                Some("user") if start.turn_id == root => found_user = true,
                Some("daemon_recovery") => (),
                _ => return false,
            }
        }
    }
    found_user && latest == Some(previous)
}

pub(super) async fn start(
    thread: &CodexThread,
    done: TurnCompleteEvent,
    outgoing: &ThreadScopedOutgoingMessageSender,
) {
    let (Some(root), Some(path)) = (done.root_turn_id, thread.rollout_path()) else {
        return;
    };
    let config = thread.config_snapshot().await;
    if config.originator != "codex-tui" || config.parent_thread_id.is_some() || config.ephemeral {
        return;
    }
    if let Err(err) = thread.flush_rollout().await {
        tracing::warn!(%err, "Could not save the previous turn");
        return;
    }
    let (history, _, _) = match codex_rollout::RolloutRecorder::load_rollout_items(&path).await {
        Ok(data) => data,
        Err(err) => {
            tracing::warn!(%err, "Could not check previous turns for independent work");
            return;
        }
    };
    if !eligible(&history, &root, &done.turn_id) {
        return;
    }
    let Some(context) = history.iter().rev().find_map(|item| match item {
        RolloutItem::TurnContext(c) if c.turn_id.as_ref() == Some(&done.turn_id) => Some(c),
        _ => None,
    }) else {
        return;
    };
    if context.model != config.model
        || context.permission_profile != config.permission_profile
        || context.approval_policy != config.approval_policy
        || context.cwd != *config.cwd()
        || context.realtime_active == Some(true)
    {
        return;
    }
    let fragment = ContextualUserFragment::into(InternalModelContextFragment::new(
        InternalContextSource::from_static(TRIGGER),
        INSTRUCTION.to_owned(),
    ));
    let request =
        TurnInputRequest::new(TurnInput::ResponseItem(fragment)).on_start(TurnStartOptions {
            root_turn_id: Some(root),
            turn_trigger: Some(TRIGGER.into()),
            cyber_access_program: context.cyber_access_program,
            ..Default::default()
        });
    match thread.continue_turn_if_idle(request, done.turn_id).await {
        Ok(TurnInputSubmission::Started { .. }) => {
            outgoing
                .send_server_notification(ServerNotification::Warning(
                    codex_app_server_protocol::WarningNotification {
                        thread_id: Some(thread.startup_metadata().thread_id.to_string()),
                        message:
                            "Codex paused the refused work and is checking for independent tasks."
                                .into(),
                    },
                ))
                .await;
        }
        Ok(_) => (),
        Err(err) => tracing::warn!(%err, "Could not start independent work"),
    }
}
