//! [ag] Resolve the owner of a proxy request and deduplicate approval prompts.

use super::*;

impl NetworkApprovalService {
    pub(super) async fn resolve_single_active_call(
        &self,
    ) -> Option<Arc<ActiveNetworkApprovalCall>> {
        let calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Shared proxy requests can still arrive without an execution ID. Only pick an owner when
        // there is exactly one candidate; with concurrent calls, canceling one would be a guess.
        if calls.active_calls.len() == 1 {
            return calls.active_calls.values().next().cloned();
        }

        None
    }

    pub(super) async fn resolve_active_call_by_execution_id(
        &self,
        execution_id: &str,
    ) -> Option<Arc<ActiveNetworkApprovalCall>> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .active_calls
            .get(execution_id)
            .cloned()
    }

    pub(super) async fn resolve_active_call_attribution(&self) -> ActiveNetworkApprovalAttribution {
        let calls = self
            .calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match calls.active_calls.len() {
            0 => ActiveNetworkApprovalAttribution::None,
            1 => calls.active_calls.values().next().cloned().map_or(
                ActiveNetworkApprovalAttribution::None,
                ActiveNetworkApprovalAttribution::Single,
            ),
            _ => ActiveNetworkApprovalAttribution::Ambiguous,
        }
    }

    pub(super) async fn resolve_request_attribution(
        &self,
        request: &NetworkPolicyRequest,
    ) -> Option<NetworkRequestAttribution> {
        if let Some(execution_id) = request.execution_id.as_deref() {
            let call = self
                .resolve_active_call_by_execution_id(execution_id)
                .await?;
            let environment_id = request
                .environment_id
                .clone()
                .unwrap_or_else(|| call.environment_id.clone());
            return (call.environment_id == environment_id).then_some(NetworkRequestAttribution {
                reviewed_action_root_turn_id: call.root_turn_id.clone(),
                owner_call: Some(call),
                environment_id: Some(environment_id),
            });
        }

        if let Some(environment_id) = request.environment_id.clone() {
            let owner_call = match self.resolve_active_call_attribution().await {
                ActiveNetworkApprovalAttribution::Single(call) => {
                    (call.environment_id == environment_id).then_some(call)
                }
                ActiveNetworkApprovalAttribution::None
                | ActiveNetworkApprovalAttribution::Ambiguous => None,
            };
            return Some(NetworkRequestAttribution {
                owner_call,
                environment_id: Some(environment_id),
                reviewed_action_root_turn_id: None,
            });
        }

        match self.resolve_active_call_attribution().await {
            ActiveNetworkApprovalAttribution::None => Some(NetworkRequestAttribution {
                owner_call: None,
                environment_id: None,
                reviewed_action_root_turn_id: None,
            }),
            ActiveNetworkApprovalAttribution::Single(call) => {
                let environment_id = call.environment_id.clone();
                Some(NetworkRequestAttribution {
                    owner_call: Some(call),
                    environment_id: Some(environment_id),
                    reviewed_action_root_turn_id: None,
                })
            }
            ActiveNetworkApprovalAttribution::Ambiguous => None,
        }
    }

    pub(super) fn get_or_create_pending_approval(
        &self,
        key: PendingHostApprovalKey,
    ) -> (Arc<PendingHostApproval>, bool) {
        let mut pending = self
            .pending_host_approvals
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = pending.executions.get(&key).cloned() {
            return (existing, false);
        }

        let created = Arc::new(PendingHostApproval::new());
        pending.executions.insert(key, Arc::clone(&created));
        (created, true)
    }
}
