//! [ag] Bind a local command's proxy before the daemon prepares its sandbox.

use super::{Backend, Launch, Link, Ticket, receive, send, spawn_worker};
use crate::config::{NetworkProxySpec, StartedNetworkProxy};
use crate::network_policy_decision::denied_network_policy_message;
use crate::tools::sandboxing::{ToolCtx, ToolError};
use crate::unified_exec::UnifiedExecProcess;
use anyhow::{Context, Result, ensure};
use codex_network_proxy::{
    BlockedRequest, LocalBindingPolicy, ManagedNetworkSandboxContext, ManagedProxyRouting,
    NetworkProxy, NetworkProxyAuditMetadata, PreparedNetworkRoute,
};
use codex_protocol::models::PermissionProfile;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

#[derive(Serialize, Deserialize)]
pub(super) struct Plan {
    spec: NetworkProxySpec,
    permissions: PermissionProfile,
    audit: NetworkProxyAuditMetadata,
    environment: String,
    execution: String,
    env: HashMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct Prepared {
    env: HashMap<String, String>,
    route: ManagedNetworkSandboxContext,
}

pub(super) struct Runtime {
    _server: StartedNetworkProxy,
    _execution: NetworkProxy,
    blocked: mpsc::Receiver<String>,
    pub(super) denied: Option<String>,
}

pub(super) async fn denial(runtime: &mut Option<Runtime>) {
    let Some(runtime) = runtime.as_mut().filter(|runtime| runtime.denied.is_none()) else {
        return std::future::pending().await;
    };
    runtime.denied = Some(
        runtime
            .blocked
            .recv()
            .await
            .unwrap_or_else(|| "The terminal lost its network proxy".to_string()),
    );
}

pub(super) async fn prepare(link: &mut Link, plan: Plan) -> Result<Runtime> {
    let (tx, blocked) = mpsc::channel(1);
    let observer = Arc::new(move |request: BlockedRequest| {
        let tx = tx.clone();
        async move {
            codex_sandboxing::record_network_sandbox_violation(&request);
            if let Some(message) = denied_network_policy_message(&request) {
                let _ = tx.try_send(message);
            }
        }
    });
    let server = plan
        .spec
        .start_proxy(
            crate::NetworkProxyHosting::Local,
            &plan.permissions,
            ManagedProxyRouting::DedicatedListeners,
            LocalBindingPolicy::DefaultFalse,
            None,
            Some(observer),
            false,
            plan.audit,
        )
        .await?;
    let execution = server.proxy().for_execution(
        &plan.environment,
        &plan.execution,
        uuid::Uuid::new_v4().to_string(),
        None,
        None,
    )?;
    let child = execution.prepare_for_optional_environment(plan.env, Some(&plan.environment))?;
    let response = Prepared {
        env: child.env,
        route: child.sandbox_context.portable,
    };
    send(
        &mut link.writer,
        &std::result::Result::<_, String>::Ok(response),
    )
    .await?;
    Ok(Runtime {
        _server: server,
        _execution: execution,
        blocked,
        denied: None,
    })
}

pub(crate) struct Pending(Link);

impl Pending {
    pub(crate) async fn bind(
        ctx: &ToolCtx,
        network: &NetworkProxy,
        environment: &str,
        env: &HashMap<String, String>,
    ) -> Result<Option<(Self, HashMap<String, String>, PreparedNetworkRoute)>> {
        let turn = &ctx.step_context.turn;
        if !super::enabled() || !turn.launch_environment.is_managed() {
            return Ok(None);
        }
        let Some(execution) = network.static_execution_id(environment) else {
            return Ok(None);
        };
        let Some(spec) = turn.config.permissions.network.as_ref() else {
            return Ok(None);
        };
        let spec = spec
            .with_exec_policy_network_rules(ctx.session.services.exec_policy.current().as_ref())?;
        if !spec.matches_static_terminal_policy(&network.current_cfg().await?) {
            return Ok(None);
        }
        let plan = Plan {
            spec,
            permissions: turn.config.permissions.permission_profile().clone(),
            audit: ctx.session.services.network_proxy_audit_metadata.clone(),
            environment: environment.to_owned(),
            execution: execution.to_owned(),
            env: env.clone(),
        };
        let mut link = spawn_worker(&[])?;
        send(&mut link.writer, &Backend::Proxy(Box::new(plan))).await?;
        let prepared: std::result::Result<Prepared, String> = receive(&mut link.reader).await?;
        let Prepared { env, route } = prepared.map_err(anyhow::Error::msg)?;
        // This path excludes TLS interception and cannot grant access to a CA file.
        let mut sandbox = PreparedNetworkRoute::default();
        sandbox.portable = route;
        Ok(Some((Self(link), env, sandbox)))
    }

    pub(crate) async fn start(
        mut self,
        request: &crate::sandboxing::ExecRequest,
        tty: bool,
        turn: String,
    ) -> Result<UnifiedExecProcess, ToolError> {
        let ticket = self
            .launch(request, tty, turn)
            .await
            .map_err(|e| ToolError::Rejected(e.to_string()))?;
        UnifiedExecProcess::from_worker(ticket, self.0, None)
            .await
            .map_err(|e| ToolError::Rejected(e.to_string()))
    }

    async fn launch(
        &mut self,
        request: &crate::sandboxing::ExecRequest,
        tty: bool,
        turn: String,
    ) -> Result<Ticket> {
        ensure!(
            request.attachments().is_empty(),
            "Cannot add descriptors after binding the proxy"
        );
        let (program, args) = request
            .program_and_args()
            .context("Missing terminal command")?;
        let launch = Launch {
            program: program.to_owned(),
            args: args.to_vec(),
            cwd: request.cwd().to_abs_path()?.to_path_buf(),
            env: request.env().clone(),
            arg0: request.arg0().clone(),
            tty,
            sandbox: request.sandbox(),
            fds: Vec::new(),
            turn,
        };
        send(&mut self.0.writer, &launch).await?;
        let result: std::result::Result<Ticket, String> = receive(&mut self.0.reader).await?;
        result.map_err(anyhow::Error::msg)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Event, attach, serve};
    use super::*;
    use codex_network_proxy::NetworkProxyConfig;
    use codex_sandboxing::SandboxType;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream, UnixStream};

    #[tokio::test]
    async fn ag_live_proxy_keeps_dynamic_decisions_with_the_daemon() -> Result<()> {
        let mut config = NetworkProxyConfig {
            enabled: true,
            ..Default::default()
        };
        let permissions = PermissionProfile::Disabled;
        let spec =
            NetworkProxySpec::from_config_and_constraints(config.clone(), None, &permissions)?;
        let server = spec
            .start_proxy(
                crate::NetworkProxyHosting::Local,
                &permissions,
                ManagedProxyRouting::DedicatedListeners,
                LocalBindingPolicy::DefaultFalse,
                None,
                None,
                false,
                NetworkProxyAuditMetadata::default(),
            )
            .await?;
        let proxy = server.proxy();
        let fixed = proxy.for_execution(
            "local",
            "call",
            uuid::Uuid::new_v4().to_string(),
            None,
            None,
        )?;
        assert_eq!(fixed.static_execution_id("local"), Some("call"));
        assert_eq!(fixed.static_execution_id("remote"), None);
        assert!(spec.matches_static_terminal_policy(&fixed.current_cfg().await?));
        let interactive = proxy.for_execution(
            "local",
            "review",
            uuid::Uuid::new_v4().to_string(),
            None,
            Some(Arc::new(|_request| async {
                codex_network_proxy::NetworkDecision::ask("not_allowed")
            })),
        )?;
        assert_eq!(interactive.static_execution_id("local"), None);
        config.set_denied_domains(vec!["example.invalid".into()]);
        assert!(!spec.matches_static_terminal_policy(&config));
        Ok(())
    }

    #[tokio::test]
    async fn ag_live_proxy_preserves_one_connection_and_denies_after_two_changes() -> Result<()> {
        tokio::time::timeout(std::time::Duration::from_secs(10), exercise()).await?
    }

    async fn exercise() -> Result<()> {
        let mut config = NetworkProxyConfig {
            enabled: true,
            allow_local_binding: Some(true),
            allow_upstream_proxy: false,
            ..Default::default()
        };
        config.set_allowed_domains(vec!["127.0.0.1".into()]);
        config.set_denied_domains(vec!["127.0.0.2".into()]);
        let permissions = PermissionProfile::Disabled;
        let spec =
            NetworkProxySpec::from_config_and_constraints(config.clone(), None, &permissions)?;
        assert!(spec.matches_static_terminal_policy(&config));
        let plan = Plan {
            spec,
            permissions,
            env: HashMap::new(),
            environment: "local".into(),
            execution: "exec".into(),
            audit: NetworkProxyAuditMetadata::default(),
        };
        let (a, b) = UnixStream::pair()?;
        let worker = tokio::spawn(serve(Link::new(a)));
        let mut peer = Link::new(b);
        send(&mut peer.writer, &Backend::Proxy(Box::new(plan))).await?;
        let prepared: std::result::Result<Prepared, String> = receive(&mut peer.reader).await?;
        let prepared = prepared.map_err(anyhow::Error::msg)?;
        let addr = url::Url::parse(&prepared.env["HTTP_PROXY"])?;
        let addr = (addr.host_str().unwrap().to_owned(), addr.port().unwrap());
        assert!(prepared.route.loopback_ports.contains(&addr.1));
        let command = Launch {
            program: "/bin/cat".into(),
            args: vec![],
            cwd: std::env::current_dir()?,
            env: prepared.env,
            arg0: None,
            tty: true,
            sandbox: SandboxType::None,
            fds: vec![],
            turn: "turn".into(),
        };
        send(&mut peer.writer, &command).await?;
        let ticket: std::result::Result<Ticket, String> = receive(&mut peer.reader).await?;
        let mut ticket = ticket.map_err(anyhow::Error::msg)?;
        let endpoint = TcpListener::bind("127.0.0.1:0").await?;
        let target = endpoint.local_addr()?;
        let mut tunnel = BufReader::new(TcpStream::connect(&addr).await?);
        tunnel
            .write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes())
            .await?;
        let mut line = String::new();
        tunnel.read_line(&mut line).await?;
        ensure!(
            line.contains("200"),
            "Proxy refused permitted loopback connection: {line}"
        );
        while line != "\r\n" {
            line.clear();
            ensure!(
                tunnel.read_line(&mut line).await? > 0,
                "Proxy tunnel closed"
            );
        }
        let (mut target_stream, _) = endpoint.accept().await?;
        for generation in 0..=2 {
            if generation > 0 {
                drop(peer);
                peer = attach(&ticket).await?;
                peer.proposal
                    .take()
                    .unwrap()
                    .activate(&mut peer, &mut ticket)
                    .await?;
            }
            assert_eq!(ticket.generation, Some(generation));
            tunnel.write_u64(generation).await?;
            assert_eq!(target_stream.read_u64().await?, generation);
            target_stream.write_u64(generation).await?;
            assert_eq!(tunnel.read_u64().await?, generation);
        }
        let mut blocked = TcpStream::connect(&addr).await?;
        blocked
            .write_all(b"CONNECT 127.0.0.2:1234 HTTP/1.1\r\nHost: 127.0.0.2:1234\r\n\r\n")
            .await?;
        let Event::Failed(reason) = receive(&mut peer.reader).await? else {
            anyhow::bail!("Missing network denial")
        };
        assert!(reason.contains("denied"));
        worker.await??;
        Ok(())
    }
}
