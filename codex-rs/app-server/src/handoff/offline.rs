//! [ag] Verify a saved turn against the writer that the updater just retired.

use super::VerifiedTurn;
use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_core::active_turn_record::Recorder;
use codex_core::config::Config;
use codex_extension_api::ThreadStartInput;
use codex_protocol::ThreadId;
use codex_turn_recovery::Predecessor;
use codex_turn_recovery::Saved;
use codex_turn_recovery::should_register;
use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;

pub(crate) struct TurnRecovery {
    home: PathBuf,
    writer: String,
    predecessor: OnceLock<Predecessor>,
}

impl TurnRecovery {
    pub(crate) fn writer(&self) -> &str {
        &self.writer
    }

    pub(crate) fn predecessor_writer(&self) -> Option<&str> {
        self.predecessor.get().map(|source| source.writer.as_str())
    }

    pub(crate) async fn new(home: &Path) -> io::Result<Self> {
        Ok(Self {
            home: home.to_owned(),
            writer: codex_app_server_daemon::recovery_key(std::process::id())
                .await
                .map_err(io::Error::other)?,
            predecessor: OnceLock::new(),
        })
    }

    pub(crate) fn register(&self, input: &ThreadStartInput<'_, Config>) {
        if !should_register(input.config.ephemeral, input.session_source) {
            return;
        }
        let writer = self.writer.clone();
        input.thread_store.insert(Recorder(Box::new(move |active| {
            let saved = Saved {
                writer: writer.clone(),
                thread_id: active.thread_id,
                turn_id: active.turn_id.clone(),
                turn: InterruptedTurn {
                    turn_id: active.turn_id,
                    client_turn_id: active.options.client_turn_id,
                    output_schema: active.options.final_output_json_schema,
                    service_tier: active.options.service_tier,
                    cyber_access_program: active.options.cyber_access_program,
                    local_environment: Some((&active.environment).into()),
                    upgrade: None,
                },
            };
            serde_json::to_value(saved)
                .expect("the turn contains only serializable recovery fields")
        })));
    }

    // Capture the journal while the replacement still owns only its private socket.
    pub(crate) fn prepare(&self, owners: &HashSet<String>) -> Vec<String> {
        let (writer, exited_ms, ids, update_id) =
            match codex_app_server_daemon::recovery_source(&self.home) {
                Ok(Some(source)) => source,
                Ok(None) => return Vec::new(),
                Err(error) => {
                    tracing::warn!(%error, "Could not verify the previous daemon for recovery");
                    return Vec::new();
                }
            };
        self.predecessor.get_or_init(|| Predecessor {
            writer,
            update_id,
            exited_ms,
            transferred: owners.clone(),
        });
        ids.into_iter()
            .filter(|id| !owners.contains(id) && ThreadId::from_string(id).is_ok())
            .collect()
    }

    pub(crate) async fn interrupted(
        &self,
        id: &str,
        expected: Option<&str>,
        state: Option<&codex_state::StateRuntime>,
    ) -> anyhow::Result<Option<VerifiedTurn>> {
        let Some(source) = self.predecessor.get() else {
            return Ok(None);
        };
        let thread_id = ThreadId::from_string(id)?;
        if source.transferred.contains(id) || thread_id.to_string() != id {
            return Ok(None);
        }
        let Some(path) = codex_rollout::find_thread_path_by_id_str(&self.home, id, state).await?
        else {
            return Ok(None);
        };
        let Some(record) = codex_rollout::active_turn_record::latest(&path).await? else {
            return Ok(None);
        };
        let saved: Saved = serde_json::from_value(record)?;
        Ok(saved.for_writer(source, thread_id, expected))
    }
}
