//! [ag] Tag a managed daemon's regular turns during the existing history write.

use crate::TurnContext;
use crate::TurnStartOptions;
use crate::session::session::Session;
use crate::state::TurnKind;
use codex_config::TuiTools;
use codex_protocol::ThreadId;
use codex_protocol::protocol::TurnEnvironmentSelection;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
pub struct TerminalOwner(pub [u8; 32]);

pub struct ActiveTurn {
    pub thread_id: ThreadId,
    pub turn_id: String,
    pub terminal_owner: Option<TerminalOwner>,
    pub options: TurnStartOptions,
    pub environment: TurnEnvironmentSelection,
}

pub struct Recorder(pub Box<dyn Fn(ActiveTurn) -> Value + Send + Sync>);

pub(crate) async fn publish(
    session: &Session,
    context: &TurnContext,
    kind: TurnKind,
    publish: impl Future<Output = ()>,
) {
    if kind == TurnKind::Regular
        && !context.config.ephemeral
        && !context.session_source.is_non_root_agent()
        && let Some(recorder) = session.services.thread_extension_data.get::<Recorder>()
        && let Some((turn_id, options, environment)) = session.recovery_input(context)
    {
        // A second update can interrupt the continuation before the terminal reconnects.
        let terminal_owner = TuiTools::from_session(&context.config.config_layer_stack)
            .map(|tools| TerminalOwner(tools.fingerprint()))
            .or_else(|| {
                session
                    .services
                    .thread_extension_data
                    .get::<TerminalOwner>()
                    .as_deref()
                    .copied()
            });
        let turn = ActiveTurn {
            thread_id: session.thread_id(),
            turn_id,
            terminal_owner,
            options,
            environment,
        };
        codex_rollout::active_turn_record::with_record((recorder.0)(turn), publish).await;
    } else {
        publish.await;
    }
}
