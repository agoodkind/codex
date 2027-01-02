//! [ag] Connect managed daemon events to the server's existing admission and shutdown machinery.

use super::*;
use crate::transport::RemoteControlHandle;
use crate::turn_admission::TurnAdmissionPause;
use codex_daemon_lifecycle::Command;
use codex_daemon_lifecycle::Completion;
use codex_daemon_lifecycle::Role;
use codex_daemon_lifecycle::Update;
use codex_protocol::ThreadId;
use codex_utils_absolute_path::AbsolutePathBuf;
use futures::future::BoxFuture;
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::timeout;
use uuid::Uuid;

const IDLE_CHECK: Duration = Duration::from_secs(1);
const SHUTDOWN_ACK: Duration = Duration::from_secs(2);

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) async fn load_environment(config: &Config) -> IoResult<()> {
    let launch = codex_protocol::launch_environment::take_launch();
    let vars = if config.permissions.allow_login_shell {
        codex_app_server_daemon::login_environment().await?
    } else {
        launch?.ok_or_else(|| std::io::Error::other("Missing managed daemon launch environment"))?
    };
    codex_protocol::launch_environment::publish(vars);
    provider_exports::protect(config);
    Ok(())
}

pub(super) fn stderr_filter(log_dir_requested: bool, managed: bool) -> EnvFilter {
    let mut directives = String::from("error,codex_app_server::legacy_cli=warn");
    if log_dir_requested {
        directives.push_str(",codex_app_server::log_dir=warn");
    }
    if managed {
        directives.push_str(",codex_app_server::handoff=info");
    }
    EnvFilter::new(directives)
}

/// Unix daemons can accept environment updates independently of idle restarts.
pub(super) fn shutdown_access(managed: bool) -> DaemonShutdownAccess {
    if managed && codex_app_server_daemon::FORK_UPDATES {
        DaemonShutdownAccess::IdleOnly
    } else if managed && cfg!(any(target_os = "macos", target_os = "linux")) {
        DaemonShutdownAccess::EnvironmentOnly
    } else {
        DaemonShutdownAccess::Disabled
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(super) fn register_recovery(
    processor: &MessageProcessor,
    recovery: Option<handoff::TurnRecovery>,
) {
    if let Some(recovery) = recovery {
        processor
            .thread_processor
            .thread_state_manager
            .recovery
            .get_or_init(|| recovery);
    }
}

pub(super) struct Endpoint {
    role: Role,
    public_socket: AbsolutePathBuf,
    #[cfg(unix)]
    private_socket: std::path::PathBuf,
}

impl Endpoint {
    pub(super) fn new(
        home: &Path,
        managed: bool,
        transport: &AppServerTransport,
    ) -> IoResult<Self> {
        let public_socket = app_server_control_socket_path(home)?;
        let private_socket = public_socket.as_path().with_file_name("successor.sock");
        let successor = managed
            && std::env::var_os("CODEX_HANDOFF_SUCCESSOR").as_deref()
                == Some(std::ffi::OsStr::new("1"));
        let private = matches!(transport, AppServerTransport::UnixSocket { socket_path }
            if socket_path.as_path() == private_socket);
        Ok(Self {
            role: Role::at_startup(managed, successor, private),
            public_socket,
            #[cfg(unix)]
            private_socket,
        })
    }

    /// Only the server with the public socket runs Remote Control.
    pub(super) fn startup_mode(
        &self,
        requested: RemoteControlStartupMode,
    ) -> RemoteControlStartupMode {
        if !self.role.starts_remote_control() {
            RemoteControlStartupMode::DisabledEphemeral
        } else {
            requested
        }
    }

    pub(super) fn attach(self, runtime: Runtime<'_>) -> Updates<'_> {
        if self.role.manages_updates() {
            runtime.outgoing.set_retiring(false);
        }
        Updates {
            endpoint: self,
            runtime,
            pending: None,
            global_pause: false,
        }
    }
}

pub(super) struct Runtime<'a> {
    pub(super) processor: &'a Arc<MessageProcessor>,
    pub(super) outgoing: &'a Arc<OutgoingMessageSender>,
    pub(super) remote: &'a RemoteControlHandle,
    pub(super) startup_mode: RemoteControlStartupMode,
    pub(super) compression: WebSocketCompression,
    pub(super) shutdown: &'a CancellationToken,
    pub(super) initial_listener: CancellationToken,
    pub(super) events: mpsc::WeakSender<TransportEvent>,
}

pub(super) struct Updates<'a> {
    endpoint: Endpoint,
    runtime: Runtime<'a>,
    pending: Option<BoxFuture<'static, bool>>,
    global_pause: bool,
}

impl Updates<'_> {
    pub(super) fn owns_snapshot(&self) -> bool {
        self.endpoint.role.owns_public_socket()
    }

    pub(super) fn paused(&self) -> bool {
        self.global_pause && self.pending.is_some()
    }

    pub(super) async fn confirmed(&mut self) -> bool {
        match &mut self.pending {
            Some(handshake) => handshake.await,
            None => std::future::pending().await,
        }
    }

    pub(super) fn finish(
        &mut self,
        confirmed: bool,
        shutdown: &mut ShutdownState,
        clients: usize,
        tasks: &mut JoinSet<()>,
    ) {
        self.pending = None;
        if self.endpoint.role == Role::Standby && self.global_pause && !confirmed {
            self.runtime.outgoing.set_retiring(false);
        }
        self.global_pause = false;
        let processor = self.runtime.processor;
        match Completion::decide(confirmed, shutdown.requested()) {
            Completion::Shutdown => {
                shutdown.on_signal(
                    ShutdownSignal::GracefulOnly,
                    clients,
                    0,
                    &processor.turn_admission,
                );
            }
            Completion::Resume => {
                let processor = Arc::clone(processor);
                tasks.spawn(async move {
                    processor.resume_queued_turns().await;
                });
            }
            Completion::KeepStopping => {}
        }
    }

    /// A chat without a first message may still exist only in memory.
    pub(super) fn prepare_client_restart(
        &self,
        id: ThreadId,
        temporary: Option<Uuid>,
        ready: oneshot::Sender<bool>,
        tasks: &mut JoinSet<()>,
    ) {
        let processor = Arc::clone(self.runtime.processor);
        tasks.spawn(async move {
            let saved = processor
                .thread_processor
                .save_for_client_restart(id, temporary)
                .await;
            let _ = ready.send(saved);
        });
    }

    /// A loaded chat can own drafts, terminals or agent mail even between turns.
    pub(super) async fn prepare(
        &mut self,
        idle: oneshot::Sender<bool>,
        confirm: oneshot::Receiver<()>,
        running: &watch::Receiver<usize>,
        stopping: bool,
    ) {
        if !self
            .endpoint
            .role
            .accepts_prepare(self.pending.is_some(), stopping)
        {
            return;
        }
        let processor = self.runtime.processor;
        if !processor
            .thread_processor
            .thread_manager
            .list_thread_ids()
            .await
            .is_empty()
        {
            let _ = idle.send(false);
            return;
        }
        let Some(pause) = pause_if_idle(processor, running).await else {
            let _ = idle.send(false);
            return;
        };
        if idle.send(true).is_ok() {
            let admission = processor.turn_admission.clone();
            self.pending = Some(Box::pin(async move {
                let _pause = pause;
                if confirm.await.is_err() {
                    return false;
                }
                admission.begin_drain();
                true
            }));
        }
    }

    #[cfg(unix)]
    pub(super) fn mirror_environment(
        &self,
        version: &str,
        started: oneshot::Sender<()>,
        ready: oneshot::Sender<()>,
        confirm: oneshot::Receiver<()>,
        tasks: &mut JoinSet<()>,
    ) {
        if self.endpoint.role.owns_public_socket() && version == "environment/v1" {
            tasks.spawn(handoff::mirror_environment(
                self.endpoint.private_socket.clone(),
                started,
                ready,
                confirm,
            ));
        }
    }

    pub(super) async fn successor(
        &mut self,
        command: String,
        reply: oneshot::Sender<String>,
        connections: &HashMap<ConnectionId, Arc<ConnectionSessionState>>,
        tasks: &mut JoinSet<()>,
        snapshot: &mut codex_handoff_policy::RestartSnapshot,
    ) {
        let processor = self.runtime.processor;
        match self.endpoint.role.command(&command) {
            Command::Ignore => return,
            Command::Control => {
                let processor = Arc::clone(processor);
                let standby = self.endpoint.role == Role::Standby;
                let retiring = !standby && command.starts_with("transfer:retire:");
                let outgoing = Arc::clone(self.runtime.outgoing);
                let clients = connections
                    .iter()
                    .filter_map(|(id, session)| session.initialized().then_some(*id))
                    .collect();
                tasks.spawn(async move {
                    if retiring {
                        daemon_update::notify_retirement(&outgoing, clients).await;
                    }
                    let response = handoff::control(&processor, standby, &command).await;
                    let _ = reply.send(response);
                });
                return;
            }
            Command::Promote => {}
        }

        let Some(events) = self.runtime.events.upgrade() else {
            return;
        };
        #[cfg(any(unix, windows))]
        let inspect = handoff::prepare_recovery(processor).await;
        let acceptor = start_control_socket_acceptor(
            self.endpoint.public_socket.clone(),
            events,
            self.runtime.shutdown.clone(),
            DaemonShutdownAccess::IdleOnly,
            self.runtime.compression,
        )
        .await;
        match acceptor {
            Ok(listener) => drop(listener),
            Err(error) => {
                warn!("Cannot bind the public control socket: {error}");
                return;
            }
        }
        #[cfg(any(unix, windows))]
        {
            let processor = Arc::clone(processor);
            tasks.spawn(async move {
                handoff::restore_recovery(&processor, inspect).await;
            });
        }
        self.endpoint.role = Role::Public;
        *snapshot = codex_handoff_policy::RestartSnapshot::Pending;
        self.runtime.initial_listener.cancel();
        if self.runtime.startup_mode == RemoteControlStartupMode::EnabledEphemeral
            && let Err(error) = self.runtime.remote.enable_ephemeral()
        {
            warn!("Cannot enable Remote Control after promotion: {error}");
        }
        let _ = reply.send("promoted".into());
    }

    pub(super) fn start(
        &mut self,
        ready: oneshot::Sender<()>,
        acknowledged: oneshot::Receiver<()>,
        connections: &HashMap<ConnectionId, Arc<ConnectionSessionState>>,
        running: &watch::Receiver<usize>,
        stopping: bool,
    ) {
        let action = self.endpoint.role.update(self.pending.is_some(), stopping);
        if action == Update::Ignore {
            return;
        }
        let clients = connections
            .iter()
            .filter_map(|(id, session)| session.initialized().then_some(*id))
            .collect();
        self.global_pause = true;
        let processor = self.runtime.processor;
        let outgoing = self.runtime.outgoing;
        if action == Update::ReturnChats {
            outgoing.set_retiring(true);
            self.pending = Some(Box::pin(daemon_update::return_chats(
                processor.turn_admission.clone(),
                running.clone(),
                Arc::clone(outgoing),
                clients,
                Arc::clone(processor).wait_for_active_turns(),
                ready,
                acknowledged,
            )));
        } else {
            self.pending = daemon_update::start(
                &processor.turn_admission,
                running.clone(),
                Arc::clone(outgoing),
                clients,
                Arc::clone(processor).wait_for_active_turns(),
                ready,
                acknowledged,
            );
        }
    }

    /// Older updaters wait for the idle decision before acknowledging shutdown.
    pub(super) async fn shutdown_if_idle(
        &mut self,
        reply: oneshot::Sender<bool>,
        acknowledged: oneshot::Receiver<()>,
        running: &watch::Receiver<usize>,
        shutdown: &mut ShutdownState,
        clients: usize,
    ) {
        if self.pending.is_some() {
            let _ = reply.send(false);
            return;
        }
        let processor = self.runtime.processor;
        let Some(_pause) = pause_if_idle(processor, running).await else {
            let _ = reply.send(false);
            return;
        };
        if reply.send(true).is_ok()
            && matches!(timeout(SHUTDOWN_ACK, acknowledged).await, Ok(Ok(())))
        {
            shutdown.on_signal(
                ShutdownSignal::GracefulOnly,
                clients,
                0,
                &processor.turn_admission,
            );
        }
    }
}

async fn pause_if_idle(
    processor: &MessageProcessor,
    running: &watch::Receiver<usize>,
) -> Option<TurnAdmissionPause> {
    let check = processor
        .turn_admission
        .pause_if_idle(running, processor.idle_for_update());
    timeout(IDLE_CHECK, check).await.ok().flatten()
}
