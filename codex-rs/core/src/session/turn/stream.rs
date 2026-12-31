//! [ag] Stop a replaced request and coordinate pending questions with the tool drain.

use crate::client_common::SamplingStream;
use crate::session::turn_context::TurnContext;
use crate::session::turn_suspension::question;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(super) fn cancel_replaced_request(stream: &mut SamplingStream) {
    if let Some(interrupt) = stream.interrupt.take() {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        let _ = interrupt.send(codex_api::ResponseInterrupt::Cancel { deadline });
    }
    stream.consumer_dropped.cancel();
}

pub(super) async fn drain_or_pause(
    waiting_call: Option<String>,
    turn: &TurnContext,
    cancellation: &CancellationToken,
    drain: impl Future<Output = ()>,
) {
    if let Some(id) = waiting_call {
        tokio::select! {
            biased;
            () = question::pause(turn, cancellation, &id) => {}
            () = drain => {}
        }
    } else {
        drain.await;
    }
}
