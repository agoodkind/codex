//! Settles completed responses and releases output according to the configured processing mode.

use crate::client_common::ChargePosting;
use crate::client_common::ResponseEvent;
use crate::client_common::SamplingEvent;
use crate::client_common::SamplingOutput;
use crate::client_common::sampling_output;
use crate::hook_runtime::sampling::SamplingAttempt;
use codex_api::ApiError;
use codex_hooks::ModelRequestHookEvent;
use codex_protocol::error::CodexErr;
use codex_protocol::error::CodexErrorDetails;
use codex_protocol::error::Result;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use tokio::sync::mpsc;

const MAX_BUFFERED_EVENTS: usize = 65_535;

#[derive(Default)]
pub(super) struct ResponseDelivery {
    #[cfg(unix)]
    worker: Option<Arc<crate::unified_exec::host::response::Sampling>>,
    attempt: Option<SamplingAttempt>,
    held: Vec<ResponseEvent>,
    wait_for_output: bool,
    pub(super) settlement_started: Arc<AtomicBool>,
    settlement: Option<(
        Arc<crate::session::session::Session>,
        Arc<crate::session::turn_context::TurnContext>,
    )>,
}

impl ResponseDelivery {
    pub(super) fn new(
        attempt: &mut Option<SamplingAttempt>,
        settlement: Option<(
            Arc<crate::session::session::Session>,
            Arc<crate::session::turn_context::TurnContext>,
        )>,
        wait_for_output: bool,
    ) -> Self {
        Self {
            #[cfg(unix)]
            worker: crate::unified_exec::host::response::ACTIVE
                .try_with(Arc::clone)
                .ok(),
            attempt: attempt.take(),
            held: Vec::new(),
            wait_for_output,
            settlement_started: Default::default(),
            settlement,
        }
    }

    pub(super) fn would_overflow(
        &self,
        event: &std::result::Result<ResponseEvent, ApiError>,
    ) -> bool {
        self.held.len() >= MAX_BUFFERED_EVENTS && event.as_ref().is_ok_and(|item| self.holds(item))
    }

    fn holds(&self, item: &ResponseEvent) -> bool {
        if self.wait_for_output && matches!(sampling_output(item), SamplingOutput::Provisional) {
            return true;
        }
        !matches!(
            item,
            ResponseEvent::Completed { .. } | ResponseEvent::SafetyBuffering(_)
        ) && self.settlement.as_ref().is_some_and(|(_, turn)| {
            turn.config.response_process_mode
                == codex_config::config_toml::ResponseProcessMode::AfterCompleteResponse
        })
    }

    /// Return false when the turn has stopped receiving this attempt's output.
    pub(super) async fn send_or_hold(
        &mut self,
        event: Result<ResponseEvent>,
        tx: &mpsc::Sender<SamplingEvent>,
    ) -> bool {
        let passthrough =
            self.attempt.is_none() && self.settlement.is_none() && !self.wait_for_output;
        if passthrough {
            return tx.send(event.into()).await.is_ok();
        }
        let report = match &event {
            Ok(ResponseEvent::Completed {
                response_id,
                token_usage,
                ..
            }) => ModelRequestHookEvent::completed(response_id, token_usage.as_ref()),
            Err(error) => ModelRequestHookEvent::failed(error),
            Ok(item) if self.holds(item) => {
                if let Ok(item) = event {
                    self.held.push(item);
                }
                return true;
            }
            Ok(item) => {
                if self.wait_for_output && matches!(sampling_output(item), SamplingOutput::Accepted)
                {
                    self.wait_for_output = false;
                    if !self.release_held(tx).await {
                        return false;
                    }
                }
                return tx.send(event.into()).await.is_ok();
            }
        };
        // [ag] Only the owner of the response may run completion hooks and post usage.
        #[cfg(unix)]
        if let Some(worker) = self.worker.as_ref()
            && !worker.begin_settlement().await
        {
            return false;
        }
        let hooks = self.attempt.as_mut().and_then(|attempt| {
            let owner = attempt.owner_cancellation.clone();
            attempt.start_post_hooks(report).map(|hooks| (owner, hooks))
        });
        let hook_output = if let Some((owner, hooks)) = hooks {
            tokio::select! {
                biased;
                () = tx.closed() => return false,
                () = owner.cancelled() => return false,
                output = hooks => output,
            }
        } else {
            Default::default()
        };
        self.attempt = None;
        let terminal = SamplingEvent {
            event,
            hook_output: crate::client_common::SamplingCharge {
                hooks: hook_output,
                ..Default::default()
            },
        };
        let released = self.release(terminal, tx).await;
        match released {
            Ok(delivered) => delivered,
            Err(error) => tx.send(Err(error).into()).await.is_ok(),
        }
    }

    async fn release(
        &mut self,
        mut terminal: SamplingEvent,
        tx: &mpsc::Sender<SamplingEvent>,
    ) -> Result<bool> {
        if self.settlement.is_some()
            && matches!(terminal.event, Ok(ResponseEvent::Completed { .. }))
        {
            self.settlement_started.store(true, Ordering::Release);
        }
        if let Some((session, turn)) = &self.settlement
            && let Ok(ResponseEvent::Completed { token_usage, .. }) = &terminal.event
        {
            let mut usage = crate::client_common::SamplingUsage {
                provider: token_usage.clone(),
                charge: std::mem::take(&mut terminal.hook_output),
            };
            usage.charge.posting = match session
                .record_rollout_budget_usage(&turn.sub_id, &usage)
                .await
            {
                Ok(()) => ChargePosting::Posted,
                Err(error)
                    if matches!(error.details(), CodexErrorDetails::SessionBudgetExceeded) =>
                {
                    ChargePosting::PostedTurnExhausted
                }
                Err(error) => return Err(error),
            };
            terminal.hook_output = usage.charge;
        }
        if terminal.event.is_ok() && !self.release_held(tx).await {
            return Ok(false);
        }
        Ok(tx.send(terminal).await.is_ok())
    }

    async fn release_held(&mut self, tx: &mpsc::Sender<SamplingEvent>) -> bool {
        for item in std::mem::take(&mut self.held) {
            if tx.send(Ok(item).into()).await.is_err() {
                return false;
            }
        }
        true
    }

    pub(super) async fn finish_eof(&mut self, tx: &mpsc::Sender<SamplingEvent>) {
        let Some(mut attempt) = self.attempt.take() else {
            return;
        };
        let owner = attempt.owner_cancellation.clone();
        if let Some(hooks) = attempt.start_post_hooks(ModelRequestHookEvent::failed(
            &CodexErr::Stream("stream closed before response.completed".into()),
        )) {
            tokio::select! {
                biased;
                () = tx.closed() => {}
                () = owner.cancelled() => {}
                _ = hooks => {}
            }
        }
    }
}

#[cfg(all(test, unix))]
#[tokio::test]
async fn ag_live_compaction_only_the_current_owner_settles_usage() {
    use crate::unified_exec::host::response::{ACTIVE, Sampling};
    let (session, turn) = crate::session::tests::make_session_and_context().await;
    let session = Arc::new(session);
    let turn = Arc::new(turn);
    let mut delivered = 0;
    for committed in [true, false] {
        let worker = Arc::new(Sampling::default());
        worker.resumable.store(true, Ordering::Release);
        let mut delivery = ACTIVE.sync_scope(Arc::clone(&worker), || {
            ResponseDelivery::new(
                &mut None,
                Some((Arc::clone(&session), Arc::clone(&turn))),
                false,
            )
        });
        let (tx, mut rx) = mpsc::channel(1);
        let event = Ok(ResponseEvent::Completed {
            response_id: "one-response".into(),
            token_usage: Some(codex_protocol::protocol::TokenUsage {
                total_tokens: 42,
                ..Default::default()
            }),
            usage_metadata: None,
            reasoning_removals: None,
            end_turn: Some(true),
            engine_timing: None,
        });
        let guard = worker.reserve_pause().unwrap();
        worker.detached.store(true, Ordering::Release);
        let send = delivery.send_or_hold(event, &tx);
        tokio::pin!(send);
        assert!(futures::poll!(send.as_mut()).is_pending());
        worker.detached.store(committed, Ordering::Release);
        drop(guard);
        assert_eq!(send.await, !committed);
        if let Ok(event) = rx.try_recv() {
            assert!(matches!(event.hook_output.posting, ChargePosting::Posted));
            delivered += 1;
        }
        assert!(worker.reserve_pause().is_none());
    }
    assert_eq!(delivered, 1);
}
