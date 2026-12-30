//! [ag] Replace a model request without interrupting the execution or its tools.

use super::new_submission_id;
use super::session::Session;
use super::session::SessionConfiguration;
use super::session::SessionSettingsUpdate;
use super::step_activation::check_turn_authority;
use super::step_settings::ResolvedStepSettings;
use super::thread_settings;
use super::turn_context::PredictionSource;
use super::turn_context::TurnContext;
use crate::WithTurnExtensionData;
use crate::state::TurnAdmission;
use crate::state::TurnKind;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::openai_models::MODEL_SPECIALTY_CYBER;
use codex_protocol::openai_models::ModelOrigin;
use codex_protocol::protocol::ThreadSettingsOverrides;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Default)]
pub(crate) struct Generation {
    pub(crate) replaced: CancellationToken,
    finishing: AtomicBool,
}

impl Generation {
    pub(super) fn reopen(&self) {
        self.finishing.store(false, Ordering::Release);
    }
}

fn invalid(error: impl ToString) -> CodexErr {
    CodexErr::InvalidRequest(error.to_string())
}

impl Session {
    /// Serialize the decision to finish with publication of a replacement.
    pub(super) async fn finish_generation(&self, turn: &TurnContext) -> bool {
        let _active = self.active_turn.lock().await;
        turn.generation.finishing.store(true, Ordering::Release);
        !turn.generation.replaced.is_cancelled()
    }

    pub(super) async fn replacement_context(
        &self,
        turn: &TurnContext,
    ) -> CodexResult<Arc<TurnContext>> {
        let active = self.active_turn.lock().await;
        active
            .as_ref()
            .and_then(|active| active.running())
            .filter(|task| {
                task.turn_context.same_execution(turn) && !task.cancellation_token.is_cancelled()
            })
            .map(|task| Arc::clone(&task.turn_context))
            .ok_or(CodexErr::TurnAborted)
    }

    async fn prepare_model_switch(
        &self,
        turn: &TurnContext,
        current: &ResolvedStepSettings,
        candidate: &SessionConfiguration,
        updates: &SessionSettingsUpdate,
    ) -> CodexResult<(TurnContext, bool)> {
        let config = &candidate.original_config_do_not_use;
        let provider_changed = config.model_provider_id != turn.config.model_provider_id;
        if provider_changed && updates.turn_extension_init.is_none() {
            return Err(invalid(
                "The chat provider changed. Select the provider and model together.",
            ));
        }
        let environments = self.services.turn_environments.selections();
        let mut selected = current
            .selected()
            .apply(
                &updates.step_settings,
                &candidate.step_settings_constraints(&environments),
            )
            .map_err(invalid)?;
        if updates.persist_effort {
            selected.effort_before_override = None;
        }
        let model_changed = provider_changed
            || selected.collaboration_mode.model() != current.selected_collaboration_mode().model();
        if model_changed
            && turn
                .extension_data
                .get::<crate::agent::helper_daybreak::SavedIntent>()
                .is_some()
        {
            return Err(invalid(
                "Change the model on the next turn when using a saved Daybreak choice.",
            ));
        }
        let catalog = candidate.models_manager(self);
        let mut model_info = if model_changed {
            Arc::new(
                selected
                    .resolve_model_info(catalog.as_ref(), &candidate.model_info_overrides)
                    .await,
            )
        } else {
            Arc::clone(&current.model_info)
        };
        if model_changed {
            // A new view owns the destination's review instructions. Keep every restriction
            // the running execution already enforces, including on a switch back.
            let destination = Arc::make_mut(&mut model_info);
            for previous in [turn.model_info(), &current.model_info] {
                if previous.origin == ModelOrigin::Synthetic
                    || destination.origin == ModelOrigin::Synthetic
                {
                    return Err(invalid("Select a model with a complete catalog entry."));
                }
                let cyber = Some(MODEL_SPECIALTY_CYBER);
                if (previous.model_specialty.as_deref() == cyber)
                    != (destination.model_specialty.as_deref() == cyber)
                    || previous.guardian != destination.guardian
                    || previous.auto_review_model_override != destination.auto_review_model_override
                {
                    return Err(invalid(
                        "This model requires a different approval policy. Select it after the turn finishes.",
                    ));
                }
                destination.node_repl_disabled |= previous.node_repl_disabled;
                destination.node_repl_auto_review_required |=
                    previous.computer_use_review_required();
            }
        }
        let mut next = ResolvedStepSettings::new(Arc::new(selected), model_info, &self.features);
        next.mode_revision = current.mode_revision;
        next.mcp_approvals_reviewer_override = current.mcp_approvals_reviewer_override;
        if updates
            .step_settings
            .service_tier
            .as_ref()
            .is_some_and(Option::is_some)
            && next.service_tier.is_none()
        {
            return Err(invalid("The selected model does not support this speed."));
        }
        let restart = model_changed
            || next.effective_reasoning_effort() != current.effective_reasoning_effort()
            || next.service_tier != current.service_tier;
        let mut context_config = (*turn.config).clone();
        context_config
            .model_provider_id
            .clone_from(&config.model_provider_id);
        context_config
            .model_provider
            .clone_from(&config.model_provider);
        context_config
            .model_catalog
            .clone_from(&config.model_catalog);
        context_config.model = Some(next.selected_collaboration_mode().model().to_owned());
        context_config.model_reasoning_effort = next.reasoning_effort().cloned();
        context_config.service_tier.clone_from(&next.service_tier);
        Self::apply_effective_web_search_mode(candidate, &mut context_config);
        let mut replacement = turn.model_view(
            context_config,
            Arc::new(next),
            catalog.try_list_models().map_err(invalid)?,
        );
        replacement.provider = Arc::clone(&candidate.provider);
        replacement.models_manager = Arc::clone(catalog);
        replacement.model_client = Arc::new(candidate.model_client(self).clone());
        Ok((replacement, restart))
    }

    #[expect(
        clippy::await_holding_invalid_type,
        reason = "serialize the selection with step capture and completion"
    )]
    pub(crate) async fn switch_turn_model(
        &self,
        turn_id: &str,
        settings: WithTurnExtensionData<ThreadSettingsOverrides>,
    ) -> CodexResult<()> {
        let _guard = thread_settings::acquire_persistence_lock(self).await;
        let target = self
            .live_turn_settings(turn_id)
            .await
            .ok_or_else(|| invalid("This turn is no longer active."))?;
        let turn = &target.turn;
        let current = &target.current;
        let mut updates =
            thread_settings::prepare_update(settings, &self.services.selected_capability_roots);
        updates.persist_effort = updates.step_settings.effort.is_some();
        if updates.step_settings.service_tier.is_some()
            && let Some(reason) = crate::agent::host::service_tier_override_rejection(self)
        {
            return Err(invalid(reason));
        }
        let candidate = {
            let state = self.state.lock().await;
            self.prepare_settings(&state.session_configuration, &updates)
                .map_err(invalid)?
        };
        let (replacement, restart) = self
            .prepare_model_switch(turn, current, &candidate, &updates)
            .await?;
        let catalog = candidate.models_manager(self);
        let next = &replacement.initial_settings;
        let mut active = self.active_turn.lock().await;
        let running = active
            .as_mut()
            .and_then(|active| target.running_mut(active))
            .filter(|running| {
                running.kind == TurnKind::Regular
                    && matches!(running.admission, TurnAdmission::Granted { .. })
            })
            .filter(|running| Arc::ptr_eq(&running.turn_context, turn))
            .filter(|_| !turn.generation.finishing.load(Ordering::Acquire))
            .ok_or_else(|| invalid("This turn is no longer available for model changes."))?;
        if !Arc::ptr_eq(current, &turn.next_step_settings())
            || super::cyber_fallback::is_retrying(turn)
        {
            return Err(invalid(
                "The turn settings changed. Select the model again.",
            ));
        }
        let mut rejection = None;
        let commit = self
            .update_settings_if(updates, |_, updated| {
                let validate = || {
                    if updated.step_settings != candidate.step_settings
                        || !Arc::ptr_eq(updated.models_manager(self), catalog)
                    {
                        return Err("The model catalog changed. Select the model again.".to_owned());
                    }
                    self.validate_active_step_settings(
                        turn,
                        next,
                        updated,
                        &self.services.turn_environments.selections(),
                    )
                    .map_err(|err| err.to_string())?;
                    check_turn_authority(turn, current, next, &updated.original_config_do_not_use)
                };
                rejection = validate().err();
                rejection.is_none()
            })
            .await
            .map_err(invalid)?
            .ok_or_else(|| invalid(rejection.expect("rejected selection must include a reason")))?;
        if restart {
            let store = &self.services.thread_extension_data;
            store.insert_arc(Arc::clone(&next.model_info.model));
            if let Some(source) = store.get::<PredictionSource>() {
                source.invalidate_for_model_switch(turn_id);
            }
            running.turn_context = Arc::new(replacement);
            turn.generation.replaced.cancel();
        }
        drop(active);
        thread_settings::emit_applied(self, new_submission_id(), commit.snapshot).await;
        Ok(())
    }
}
