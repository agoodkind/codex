use super::super::ModeKind;
use super::super::StatusSurfaceOverrides;
use super::super::user_messages::*;
use codex_protocol::config_types::CollaborationMode;
use codex_protocol::config_types::CollaborationModeMask;
use codex_protocol::openai_models::ReasoningEffort as ReasoningEffortConfig;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use std::collections::HashMap;
use std::collections::VecDeque;

const VERSION: u32 = 1;

// A launcher can rewrite the handoff before the replacement opens the editor.
// Keep unrecognized preferences intact until the editor can report them.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Preference<T> {
    Known(T),
    Unreadable(serde_json::Value),
}

impl<T: Default> Default for Preference<T> {
    fn default() -> Self {
        Self::Known(T::default())
    }
}

impl<T: Default> Preference<T> {
    fn restore(self, unreadable: &mut Option<serde_json::Value>) -> T {
        match self {
            Self::Known(value) => value,
            Self::Unreadable(raw) => {
                *unreadable = Some(raw);
                T::default()
            }
        }
    }

    fn save(value: T, unreadable: &Option<serde_json::Value>) -> Self {
        match unreadable {
            Some(raw) => Self::Unreadable(raw.clone()),
            None => Self::Known(value),
        }
    }
}

#[derive(Clone, Default)]
struct Unreadable {
    effort: Option<serde_json::Value>,
    plan: Option<serde_json::Value>,
    status: Option<serde_json::Value>,
}

#[derive(Clone)]
pub(crate) struct Input {
    pub(super) live: ThreadInputState,
    unreadable: Unreadable,
}

impl Input {
    pub(super) fn new(live: ThreadInputState) -> Self {
        Self {
            live,
            unreadable: Unreadable::default(),
        }
    }

    pub(super) fn warn(&self, chat: &mut super::ChatWidget) {
        if self.unreadable.effort.is_some() || self.unreadable.plan.is_some() {
            chat.add_warning_message(
                "Codex could not restore the saved reasoning effort preferences.".into(),
            );
        }
        if self.unreadable.status.is_some() {
            chat.add_warning_message(
                "Codex could not restore the status line and terminal title preferences.".into(),
            );
        }
    }
}

impl std::ops::Deref for Input {
    type Target = ThreadInputState;

    fn deref(&self) -> &Self::Target {
        &self.live
    }
}

impl std::ops::DerefMut for Input {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.live
    }
}

#[derive(Serialize, Deserialize)]
struct SavedInputState {
    #[serde(default)]
    version: u32,
    provider_error: Option<codex_app_server_protocol::ModelProviderError>,
    #[serde(default)]
    questions: Option<crate::bottom_pane::QuestionState>,
    pending_thread_settings: Option<codex_app_server_protocol::ThreadSettingsUpdatedNotification>,
    initial_user_message: Option<UserMessage>,
    composer: Option<ThreadComposerState>,
    // [ag] Stashed drafts belong to the chat even when the composer is empty.
    #[serde(default)]
    stashed_draft: Option<crate::bottom_pane::ComposerDraft>,
    safety_buffering_prompt: Option<UserMessage>,
    safety_buffering_source: UserMessageSource,
    rejected_steers_queue: VecDeque<UserMessage>,
    rejected_steer_sources: VecDeque<UserMessageSource>,
    rejected_steer_history_records: VecDeque<UserMessageHistoryRecord>,
    queued_user_messages: VecDeque<QueuedUserMessage>,
    queued_user_message_history_records: VecDeque<UserMessageHistoryRecord>,
    recovered_queue: bool,
    recovered_answers: bool,
    /// Reconcile delivery against resumed history after recovery or an idle thread switch.
    reconnect_pending: bool,
    user_turn_pending_start: bool,
    pending_user_message_client_id: Option<String>,
    submit_pending_steers_after_interrupt: bool,
    current_collaboration_mode: CollaborationMode,
    #[serde(with = "super::collaboration_mask")]
    active_collaboration_mask: Option<CollaborationModeMask>,
    #[serde(default)]
    effort_before_persistent: Preference<HashMap<ModeKind, ReasoningEffortConfig>>,
    #[serde(default)]
    plan_mode_reasoning_effort: Preference<Option<ReasoningEffortConfig>>,
    #[serde(default)]
    status_surface_overrides: Preference<StatusSurfaceOverrides>,
    task_running: bool,
    agent_turn_running: bool,
    input_turn_id: Option<String>,
}

pub(super) fn serialize<S: Serializer>(state: &Input, serializer: S) -> Result<S::Ok, S::Error> {
    let ThreadInputState {
        provider_error,
        questions,
        pending_thread_settings,
        initial_user_message,
        composer,
        stashed_draft,
        safety_buffering_prompt,
        safety_buffering_source,
        rejected_steers_queue,
        rejected_steer_sources,
        rejected_steer_history_records,
        queued_user_messages,
        queued_user_message_history_records,
        recovered_queue,
        recovered_answers,
        reconnect_pending,
        user_turn_pending_start,
        pending_user_message_client_id,
        submit_pending_steers_after_interrupt,
        current_collaboration_mode,
        active_collaboration_mask,
        effort_before_persistent,
        plan_mode_reasoning_effort,
        status_surface_overrides,
        task_running,
        agent_turn_running,
        input_turn_id,
        ..
    } = state.live.clone();
    SavedInputState {
        version: VERSION,
        provider_error,
        questions,
        pending_thread_settings,
        initial_user_message,
        composer,
        stashed_draft,
        safety_buffering_prompt,
        safety_buffering_source,
        rejected_steers_queue,
        rejected_steer_sources,
        rejected_steer_history_records,
        queued_user_messages,
        queued_user_message_history_records,
        recovered_queue,
        recovered_answers,
        reconnect_pending,
        user_turn_pending_start,
        pending_user_message_client_id,
        submit_pending_steers_after_interrupt,
        current_collaboration_mode,
        active_collaboration_mask,
        effort_before_persistent: Preference::save(
            effort_before_persistent,
            &state.unreadable.effort,
        ),
        plan_mode_reasoning_effort: Preference::save(
            plan_mode_reasoning_effort,
            &state.unreadable.plan,
        ),
        status_surface_overrides: Preference::save(
            status_surface_overrides,
            &state.unreadable.status,
        ),
        task_running,
        agent_turn_running,
        input_turn_id,
    }
    .serialize(serializer)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Input, D::Error> {
    let SavedInputState {
        version,
        provider_error,
        questions,
        pending_thread_settings,
        initial_user_message,
        composer,
        stashed_draft,
        safety_buffering_prompt,
        safety_buffering_source,
        rejected_steers_queue,
        rejected_steer_sources,
        rejected_steer_history_records,
        queued_user_messages,
        queued_user_message_history_records,
        recovered_queue,
        recovered_answers,
        reconnect_pending,
        user_turn_pending_start,
        pending_user_message_client_id,
        submit_pending_steers_after_interrupt,
        current_collaboration_mode,
        active_collaboration_mask,
        effort_before_persistent,
        plan_mode_reasoning_effort,
        status_surface_overrides,
        task_running,
        agent_turn_running,
        input_turn_id,
    } = SavedInputState::deserialize(deserializer)?;
    if version > VERSION {
        return Err(serde::de::Error::custom(
            "Codex cannot read this saved input version",
        ));
    }
    let mut unreadable = Unreadable::default();
    let effort_before_persistent = effort_before_persistent.restore(&mut unreadable.effort);
    let plan_mode_reasoning_effort = plan_mode_reasoning_effort.restore(&mut unreadable.plan);
    let status_surface_overrides = status_surface_overrides.restore(&mut unreadable.status);
    let live = ThreadInputState {
        provider_error,
        questions,
        pending_thread_settings,
        initial_user_message,
        composer,
        stashed_draft,
        safety_buffering_prompt,
        safety_buffering_source,
        rejected_steers_queue,
        rejected_steer_sources,
        rejected_steer_history_records,
        queued_user_messages,
        queued_user_message_history_records,
        recovered_queue,
        recovered_answers,
        reconnect_pending,
        user_turn_pending_start,
        pending_user_message_client_id,
        submit_pending_steers_after_interrupt,
        current_collaboration_mode,
        active_collaboration_mask,
        effort_before_persistent,
        plan_mode_reasoning_effort,
        status_surface_overrides,
        task_running,
        agent_turn_running,
        input_turn_id,
        restart_forms: Default::default(),
        startup_submission: Default::default(),
        pending_steers: Default::default(),
    };
    Ok(Input { live, unreadable })
}
