//! [ag] Tag a managed daemon's regular turns during the existing history write.

use crate::TurnContext;
use crate::TurnStartOptions;
use crate::session::session::Session;
use crate::state::TaskKind;
use codex_protocol::ThreadId;
use codex_protocol::protocol::TurnEnvironmentSelection;
use serde_json::Value;

pub struct ActiveTurn {
    pub thread_id: ThreadId,
    pub turn_id: String,
    pub options: TurnStartOptions,
    pub environment: TurnEnvironmentSelection,
}

pub struct Recorder(pub Box<dyn Fn(ActiveTurn) -> Value + Send + Sync>);

pub(crate) async fn publish(
    session: &Session,
    context: &TurnContext,
    kind: TaskKind,
    publish: impl Future<Output = ()>,
) {
    if kind == TaskKind::Regular
        && !context.config.ephemeral
        && context.parent_thread_id.is_none()
        && !context.session_source.is_non_root_agent()
        && let Some(recorder) = session.services.thread_extension_data.get::<Recorder>()
        && let Some((turn_id, options, environment)) = session.recovery_input(context)
    {
        let turn = ActiveTurn {
            thread_id: session.thread_id(),
            turn_id,
            options,
            environment,
        };
        codex_rollout::active_turn_record::with_record((recorder.0)(turn), publish).await;
    } else {
        publish.await;
    }
}
