//! [ag] Daemon-owned in-process MCP server (`codex_threads`) for cross-chat tools.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::RwLock;

use codex_app_server_protocol::RequestId;
use codex_config::AppToolApproval;
use codex_config::DEFAULT_MCP_SERVER_ENVIRONMENT_ID;
use codex_config::McpServerConfig;
use codex_config::McpServerToolConfig;
use codex_config::McpServerTransportConfig;
use codex_core::ThreadManager;
use codex_core::config::Config;
use codex_extension_api::ExtensionData;
use codex_extension_api::ExtensionFuture;
use codex_extension_api::McpInProcessTransportProvider;
use codex_extension_api::McpServerContribution;
use codex_extension_api::McpServerContributionContext;
use codex_extension_api::McpServerContributor;
use codex_extension_api::SessionIsolation;
use codex_protocol::ThreadId;
use codex_protocol::protocol::SessionSource;

use crate::outgoing_message::OutgoingMessageSender;
use crate::request_processors::ThreadRequestProcessor;
use crate::thread_status::ThreadWatchManager;
use crate::turn_admission::TurnAdmission;

pub(crate) mod approvals;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) mod claude;
mod response;
mod server;
pub(crate) mod tools;

pub(crate) use codex_chat_tools::DELEGATION_TOOLS;
pub(crate) use codex_chat_tools::NAMESPACE;

/// Marker inserted on threads created/resumed exclusively by a remote-control connection.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RemoteOnlyThread;

/// Marker inserted when a local client later joins a thread that started as remote-only.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LocalClientPromoted;

pub(crate) fn isolate_structured_request(
    options: &mut codex_core::StartThreadOptions,
    source: Option<&codex_protocol::protocol::ThreadSource>,
) {
    if options.config.ephemeral
        && matches!(
            source.map(|source| source.as_str()),
            Some("prompt_suggestion" | "thread_title" | "system")
        )
    {
        options
            .thread_extension_init
            .insert(codex_core::McpServersDisabled);
    }
}

struct ThreadTransportSlot(McpInProcessTransportProvider);

pub(crate) struct DaemonThreadsHandles {
    pub(crate) thread_manager: Arc<ThreadManager>,
    pub(crate) thread_processor: ThreadRequestProcessor,
    pub(crate) thread_watch_manager: ThreadWatchManager,
    pub(crate) outgoing: Arc<OutgoingMessageSender>,
    pub(crate) turn_admission: TurnAdmission,
}

#[derive(Default)]
pub(crate) struct DaemonThreadsRuntime {
    handles: RwLock<Option<Arc<DaemonThreadsHandles>>>,
    started_calls: Mutex<HashSet<(ThreadId, String, String)>>,
    active_pending_approvals: Mutex<HashMap<RequestId, approvals::ActivePendingApproval>>,
    restored_pending_approvals: Mutex<HashMap<(ThreadId, String), approvals::ApprovalRecovery>>,
}

impl DaemonThreadsRuntime {
    pub(crate) fn bind(&self, handles: DaemonThreadsHandles) {
        *self
            .handles
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(handles));
    }

    pub(crate) fn unbind(&self) {
        *self
            .handles
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    pub(crate) fn handles(&self) -> Option<Arc<DaemonThreadsHandles>> {
        self.handles
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    async fn run_delegation_once<T, Execution>(
        &self,
        thread_id: ThreadId,
        turn_id: Option<&str>,
        call_id: &str,
        execute: impl FnOnce() -> Execution,
    ) -> Result<T, &'static str>
    where
        Execution: Future<Output = T>,
    {
        if let Some(key) = delegation_call_key(thread_id, turn_id, call_id)
            && !self
                .started_calls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(key)
        {
            return Err("This chat tool call already started");
        }
        Ok(execute().await)
    }

    pub(crate) fn is_call_started(
        &self,
        thread_id: ThreadId,
        turn_id: Option<&str>,
        call_id: &str,
    ) -> bool {
        delegation_call_key(thread_id, turn_id, call_id).is_some_and(|key| {
            self.started_calls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains(&key)
        })
    }

    pub(crate) fn execute_approved_tool<'a>(
        &'a self,
        approval: &'a approvals::PendingChatToolApproval,
    ) -> futures::future::BoxFuture<'a, Result<tools::ToolOutput, String>> {
        Box::pin(async move {
            let handles = self
                .handles()
                .ok_or_else(|| "Daemon chat tools are not initialized".to_string())?;
            self.run_delegation_once(
                approval.thread_id,
                approval.turn_id.as_deref(),
                &approval.call_id,
                || {
                    tools::execute(
                        handles.as_ref(),
                        approval.thread_id,
                        approval.turn_id.as_deref(),
                        &approval.tool_name,
                        approval.arguments.clone(),
                    )
                },
            )
            .await
            .map_err(str::to_owned)
        })
    }
}

fn delegation_call_key(
    thread_id: ThreadId,
    turn_id: Option<&str>,
    call_id: &str,
) -> Option<(ThreadId, String, String)> {
    let turn_id = turn_id.filter(|turn_id| !turn_id.is_empty())?;
    Some((thread_id, turn_id.to_owned(), call_id.to_owned()))
}

pub(crate) struct DaemonThreadsContributor {
    runtime: Arc<DaemonThreadsRuntime>,
    global_transport: McpInProcessTransportProvider,
}

impl DaemonThreadsContributor {
    pub(crate) fn new(runtime: Arc<DaemonThreadsRuntime>) -> Self {
        let global_transport = McpInProcessTransportProvider::new(Arc::new(
            server::DaemonThreadsMcpServer::new(Arc::clone(&runtime), None),
        ));
        Self {
            runtime,
            global_transport,
        }
    }

    fn is_eligible(context: &McpServerContributionContext<'_, Config>) -> bool {
        // Never collide with a user-configured server of the same name.
        if context.config().mcp_servers.get().contains_key(NAMESPACE) {
            return false;
        }
        let Some(thread_init) = context.thread_init() else {
            // Global probe (e.g. mcpServerStatus/list with serverName: "codex_threads").
            return true;
        };
        if context
            .session_source()
            .is_some_and(SessionSource::is_non_root_agent)
        {
            return false;
        }
        if matches!(
            context.session_source(),
            Some(SessionSource::Custom(source)) if source == "thread_sample"
        ) {
            return false;
        }
        if thread_init
            .get::<SessionIsolation>()
            .is_some_and(|isolation| *isolation != SessionIsolation::Inherit)
        {
            return false;
        }
        if thread_init.get::<RemoteOnlyThread>().is_some()
            && context
                .thread_store()
                .and_then(ExtensionData::get::<LocalClientPromoted>)
                .is_none()
        {
            return false;
        }
        true
    }
}

fn server_config() -> McpServerConfig {
    let prompt_tool = McpServerToolConfig {
        approval_mode: Some(AppToolApproval::Prompt),
        ..Default::default()
    };
    let mut tools = HashMap::new();
    for &name in DELEGATION_TOOLS {
        tools.insert(name.to_string(), prompt_tool.clone());
    }
    McpServerConfig {
        transport: McpServerTransportConfig::StreamableHttp {
            url: "http://127.0.0.1:0/codex_threads".to_string(),
            bearer_token_env_var: None,
            http_headers: None,
            env_http_headers: None,
            http_headers_helper: None,
            http_headers_helper_env_vars: None,
        },
        auth: Default::default(),
        environment_id: DEFAULT_MCP_SERVER_ENVIRONMENT_ID.into(),
        enabled: true,
        required: true,
        startup_readiness: Default::default(),
        supports_parallel_tool_calls: false,
        tool_input_schema_max_bytes: None,
        omit_tools_from: None,
        disabled_reason: None,
        upstream_url: None,
        startup_timeout_sec: None,
        tool_timeout_sec: None,
        default_tools_approval_mode: Some(AppToolApproval::Approve),
        enabled_tools: None,
        disabled_tools: None,
        scopes: None,
        oauth: None,
        oauth_resource: None,
        tools,
    }
}

impl McpServerContributor<Config> for DaemonThreadsContributor {
    fn id(&self) -> &'static str {
        "daemon_threads_mcp"
    }

    fn contribute<'a>(
        &'a self,
        context: McpServerContributionContext<'a, Config>,
    ) -> ExtensionFuture<'a, Vec<McpServerContribution>> {
        Box::pin(async move {
            if !Self::is_eligible(&context) {
                return Vec::new();
            }
            let transport = if let Some(thread_store) = context.thread_store() {
                let bound_thread_id = ThreadId::from_string(thread_store.level_id()).ok();
                let slot = thread_store.get_or_init(|| {
                    ThreadTransportSlot(McpInProcessTransportProvider::new(Arc::new(
                        server::DaemonThreadsMcpServer::new(
                            Arc::clone(&self.runtime),
                            bound_thread_id,
                        ),
                    )))
                });
                slot.0.clone()
            } else {
                self.global_transport.clone()
            };
            vec![McpServerContribution::InProcess {
                name: NAMESPACE.to_string(),
                config: Box::new(server_config()),
                transport,
            }]
        })
    }
}

#[cfg(test)]
mod tests;
