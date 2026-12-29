//! Keep a summary in the position where it first appeared, even if later items finish first.

use super::*;

impl ChatWidget {
    pub(in crate::chatwidget) fn reserve_before_later_item(
        &mut self,
        notification: &ServerNotification,
    ) {
        if self.transcript.reasoning.uncommitted().is_none() {
            return;
        }
        let later = match notification {
            ServerNotification::ItemStarted(n) => {
                !matches!(n.item.payload, ThreadItemPayload::Reasoning { .. })
            }
            ServerNotification::ItemCompleted(n) => {
                !matches!(n.item.payload, ThreadItemPayload::Reasoning { .. })
            }
            ServerNotification::AgentMessageDelta(_) | ServerNotification::PlanDelta(_) => true,
            _ => false,
        };
        if later {
            self.reserve_inline_reasoning();
        }
    }

    pub(in crate::chatwidget) fn reserve_inline_reasoning(&mut self) {
        if let Some(id) = self.status_state.reasoning_item_id.as_deref()
            && self.transcript.reasoning.reserve(id)
        {
            self.add_to_history(self.transcript.reasoning.clone());
            self.bump_active_cell_revision();
        }
    }

    pub(in crate::chatwidget) fn refresh_inline_reasoning(&mut self) {
        if let Some(position) = self.transcript.reasoning.position {
            self.app_event_tx.send(AppEvent::UpdateInlineReasoning(
                position,
                Box::new(self.transcript.reasoning.clone()),
            ));
        } else if self.local_settings.transcript_mode.is_owned() {
            // Fullscreen disclosure controls need a history cell. Native terminals can
            // keep the preview in the editable viewport until another item starts.
            self.reserve_inline_reasoning();
        }
    }
}
