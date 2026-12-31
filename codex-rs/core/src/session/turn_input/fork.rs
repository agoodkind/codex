//! [ag] Keep recovery data separate from thread defaults and apply user admission to explicit input.

use super::RecoveryEnvironment;
use super::Session;
use super::SubmittedTurnInput;
use super::ThreadSettingsOverrides;
use super::TurnContext;
use super::TurnOffer;
use super::TurnStartKind;
use super::TurnStartOptions;
use super::WithTurnExtensionData;
use std::sync::Arc;

impl RecoveryEnvironment {
    pub(super) fn take(
        settings: &mut WithTurnExtensionData<ThreadSettingsOverrides>,
    ) -> Option<Arc<Self>> {
        let recovery = settings.turn_extension_init.as_mut()?.remove::<Self>()?;
        // A migration supplies only this attachment. An empty initializer would clear thread defaults.
        settings.turn_extension_init = None;
        Some(recovery)
    }
}

pub(super) fn identify_recovery(start: &mut TurnStartOptions, previous_turn_id: &str) {
    if let Some(id) = codex_update_receipts::recovery_client_turn_id(
        start.turn_trigger.as_deref(),
        previous_turn_id,
    ) {
        start.client_turn_id = Some(id);
    }
}

impl TurnStartKind {
    pub(super) fn apply_plan_reentry_preference(self, session: &Session, turn: &TurnContext) {
        if self == Self::User {
            session.apply_plan_reentry_preference(turn);
        }
    }
}

impl TurnOffer {
    pub(super) fn admit_turn_start(&self, session: &Session) -> Option<Box<dyn Send>> {
        let extensions = &session.services.extensions;
        match &self.input {
            SubmittedTurnInput::UserInput { content, .. } if !content.is_empty() => {
                extensions.admit_user_turn_start(session.thread_id)
            }
            _ => extensions.admit_turn_start(),
        }
    }
}
