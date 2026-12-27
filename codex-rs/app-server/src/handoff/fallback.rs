//! [ag] Keep the active turn identities independent of the full recovery snapshot.

use super::Epoch;
use super::Router;
use super::bridge;
use crate::message_processor::MessageProcessor;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_app_server_transport::daemon_recovery::RecoverySnapshot;
use codex_app_server_transport::daemon_recovery::UpgradeContext;
use codex_app_server_transport::send_turn_snapshot;
use codex_app_server_transport::take_turn_snapshot;
use futures::future::join_all;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use uuid::Uuid;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) mod offline;

#[derive(Serialize, Deserialize)]
pub(super) struct Candidates {
    epoch: Epoch,
    final_pass: bool,
    turns: BTreeMap<String, InterruptedTurn>,
    inactive: BTreeSet<String>,
    #[serde(skip)]
    pub(super) interrupted_at_ms: Option<u64>,
}

impl Candidates {
    fn accept(mut self, current: &mut Option<Self>, target: u32) -> Result<()> {
        ensure!(self.epoch.target == target, "Wrong recovery recipient");
        if let Some(previous) = current {
            ensure!(
                self.epoch.source == previous.epoch.source
                    && (self.epoch.generation, self.final_pass)
                        >= (previous.epoch.generation, previous.final_pass)
                    && previous.interrupted_at_ms.is_none(),
                "Stale recovery records"
            );
            // A released chat can disappear from the source before its successor
            // confirms ownership. Keep its record until the ownership check.
            for (id, turn) in std::mem::take(&mut previous.turns) {
                if !self.inactive.contains(&id) {
                    self.turns.entry(id).or_insert(turn);
                }
            }
        }
        *current = Some(self);
        Ok(())
    }

    pub(super) fn merge(&self, saved: &mut RecoverySnapshot) {
        // The user may have stopped a turn after the last full checkpoint.
        if self.final_pass {
            saved
                .interrupted
                .retain(|id, _| !self.inactive.contains(id));
        }
        for (id, turn) in &self.turns {
            saved.loaded.insert(id.clone());
            if saved
                .interrupted
                .get(id)
                .is_some_and(|full| !self.final_pass || full.turn_id == turn.turn_id)
            {
                continue;
            }
            saved.reviews.remove(id);
            saved.interrupted.insert(id.clone(), turn.clone());
        }
    }
}

impl Router {
    pub(super) async fn stage_candidates(
        &self,
        processor: &MessageProcessor,
        epoch: Epoch,
        final_pass: bool,
    ) -> Result<()> {
        let manager = &processor.thread_processor.thread_manager;
        let ids = manager.list_thread_ids().await;
        let roots = join_all(ids.into_iter().map(|id| async move {
            let thread = manager.get_thread(id).await.ok()?;
            if thread.session_source().is_non_root_agent() || thread.rollout_path().is_none() {
                return None;
            }
            let Some((turn_id, options, environment)) = thread.interrupted_turn().await else {
                return Some((id.to_string(), None));
            };
            let config = thread.config_snapshot().await;
            if config.ephemeral || config.parent_thread_id.is_some() {
                return None;
            }
            let id = id.to_string();
            Some((
                id.clone(),
                Some(InterruptedTurn {
                    turn_id,
                    client_turn_id: options.client_turn_id,
                    output_schema: options.final_output_json_schema,
                    service_tier: options.service_tier,
                    cyber_access_program: options.cyber_access_program,
                    local_environment: Some((&environment).into()),
                    upgrade: Some(UpgradeContext {
                        update_id: format!("{}-{}", epoch.source, epoch.target),
                        thread_id: id,
                        settings: serde_json::Value::Null,
                        operations: Vec::new(),
                        children: Vec::new(),
                    }),
                }),
            ))
        }))
        .await;
        let mut turns = BTreeMap::new();
        let mut inactive = BTreeSet::new();
        for (id, turn) in roots.into_iter().flatten() {
            if let Some(turn) = turn {
                turns.insert(id, turn);
            } else {
                inactive.insert(id);
            }
        }
        let bytes = serde_json::to_vec(&Candidates {
            epoch,
            turns,
            inactive,
            final_pass,
            interrupted_at_ms: None,
        })?;
        let ticket = Uuid::now_v7();
        send_turn_snapshot(&self.path, ticket, &bytes).await?;
        let command = format!("transfer:candidates:{ticket}");
        ensure!(
            bridge::command(&self.path, command).await? == "staged",
            "The successor rejected the active turn records"
        );
        Ok(())
    }

    pub(super) async fn receive_candidates(&self, ticket: &str) -> Result<()> {
        let bytes = take_turn_snapshot(ticket.parse()?)?;
        let candidates: Candidates = serde_json::from_slice(&bytes)?;
        candidates.accept(&mut *self.candidates.lock().await, std::process::id())
    }

    pub(super) async fn mark_interruption(&self, update: &str) -> Result<()> {
        let mut pending = self.candidates.lock().await;
        let batch = pending.as_mut().context("Missing active turn records")?;
        let epoch = batch.epoch;
        ensure!(
            update == format!("{}-{}", epoch.source, epoch.target),
            "Wrong update"
        );
        batch
            .interrupted_at_ms
            .get_or_insert_with(|| chrono::Utc::now().timestamp_millis() as u64);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
