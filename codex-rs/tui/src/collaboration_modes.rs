//! Server collaboration-mode discovery and TUI-visible selection. Missing discovery adds no presets.

use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::CollaborationModeListParams;
use codex_app_server_protocol::CollaborationModeListResponse;
use codex_app_server_protocol::RequestId;
use codex_protocol::config_types::CollaborationModeMask;
use codex_protocol::config_types::ModeKind;
use std::time::Duration;

use crate::model_catalog::ModelCatalog;

fn filtered_presets(model_catalog: &ModelCatalog) -> Vec<CollaborationModeMask> {
    model_catalog
        .collaboration_modes
        .iter()
        .filter(|mask| mask.mode.is_some_and(ModeKind::is_tui_visible))
        .cloned()
        .collect()
}

pub(crate) fn default_mask(model_catalog: &ModelCatalog) -> Option<CollaborationModeMask> {
    let presets = filtered_presets(model_catalog);
    presets
        .iter()
        .find(|mask| mask.mode == Some(ModeKind::Default))
        .cloned()
        .or_else(|| presets.into_iter().next())
}

pub(crate) fn mask_for_kind(
    model_catalog: &ModelCatalog,
    kind: ModeKind,
) -> Option<CollaborationModeMask> {
    if !kind.is_tui_visible() {
        return None;
    }
    filtered_presets(model_catalog)
        .into_iter()
        .find(|mask| mask.mode == Some(kind.preset()))
        .map(|mut mask| {
            mask.mode = Some(kind);
            mask.name = kind.display_name().into();
            mask
        })
}

/// [ag] Each chat contributes one Delegation choice to the cycle.
pub(crate) fn next_mask(
    model_catalog: &ModelCatalog,
    current: Option<ModeKind>,
    preferred: ModeKind,
) -> Option<CollaborationModeMask> {
    if current == Some(ModeKind::Default) {
        return plan_mask(model_catalog);
    }
    let mut cycle = vec![ModeKind::Default, ModeKind::Plan, preferred];
    cycle.retain(|kind| mask_for_kind(model_catalog, *kind).is_some());
    let index = cycle.iter().position(|kind| {
        Some(*kind) == current
            || (kind.is_delegation() && current.is_some_and(ModeKind::is_delegation))
    });
    let next = index.map_or(0, |index| (index + 1) % cycle.len());
    mask_for_kind(model_catalog, *cycle.get(next)?)
}

pub(crate) fn default_mode_mask(model_catalog: &ModelCatalog) -> Option<CollaborationModeMask> {
    mask_for_kind(model_catalog, ModeKind::Default)
}

pub(crate) fn plan_mask(model_catalog: &ModelCatalog) -> Option<CollaborationModeMask> {
    mask_for_kind(model_catalog, ModeKind::Plan)
}

/// Discovery is optional even on servers that accept the rest of TUI bootstrap.
pub(crate) async fn list(request_handle: AppServerRequestHandle) -> Vec<CollaborationModeMask> {
    let response = tokio::time::timeout(
        Duration::from_secs(/*secs*/ 2),
        request_handle.request_typed::<CollaborationModeListResponse>(
            ClientRequest::CollaborationModeList {
                request_id: RequestId::String(format!(
                    "collaboration-mode-list-{}",
                    uuid::Uuid::new_v4()
                )),
                params: CollaborationModeListParams::default(),
            },
        ),
    )
    .await;
    match response {
        Ok(Ok(response)) => response
            .data
            .into_iter()
            .map(|mask| CollaborationModeMask {
                name: mask.name,
                mode: mask.mode,
                model: mask.model,
                reasoning_effort: mask.reasoning_effort,
                // The RPC intentionally omits prompts. Clear restored overrides so the server
                // supplies its current instructions when this mode is selected.
                developer_instructions: Some(None),
            })
            .collect(),
        _ => {
            tracing::warn!("optional collaborationMode/list discovery unavailable");
            Vec::new()
        }
    }
}
