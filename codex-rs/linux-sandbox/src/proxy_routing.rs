mod plan; // [ag]

#[cfg(test)]
use plan::PlannedProxyRoute;
use plan::ProxyRoutePlan;
use plan::plan_proxy_routes;
use plan::rewrite_proxy_env_value;

use crate::proxy_lifecycle::close_fd;
use crate::proxy_lifecycle::detach_bridge_stdio;
use crate::proxy_lifecycle::move_fd_above_stdio;
use crate::proxy_lifecycle::private_bridge_control;
use crate::proxy_lifecycle::receive_listener;
use crate::proxy_lifecycle::send_listener;
use crate::seccomp::ProxyRouting;
use async_lock::Semaphore;
use codex_network_proxy::ManagedNetworkSandboxContext;
use codex_network_proxy::PROXY_ATTRIBUTION_TOKEN_ENV_KEY;
use codex_network_proxy::write_attribution_frame;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::btree_map::Entry;
use std::fs::File;
use std::io;
use std::io::Read;
use std::io::Write;
use std::net::Ipv4Addr;
use std::net::Shutdown;
use std::net::SocketAddr;
use std::net::TcpListener;
use std::net::TcpStream;
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use std::os::fd::FromRawFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use url::Url;

const HOST_BRIDGE_READY: u8 = 1;
const LOOPBACK_INTERFACE_NAME: &[u8] = b"lo";
const HANDOFF_TIMEOUT: Duration = Duration::from_secs(/*secs*/ 30);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct ProxyRouteSpec {
    routes: Vec<ProxyRouteEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ProxyRouteEntry {
    env_key: String,
    control_fd: libc::c_int,
}

/// One bootstrap socketpair per upstream endpoint. Only the sandbox end crosses exec.
pub(crate) struct HostProxyBridge {
    endpoint: SocketAddr,
    routing: ProxyRouting,
    host_control: UnixStream,
    sandbox_control: File,
    attribution_token: Option<String>,
}

impl HostProxyBridge {
    pub(crate) fn into_sandbox_control(self) -> File {
        self.sandbox_control
    }
}

/// Start bridge threads only in the outer supervisor, after the child inherits
/// the command's stdio. If setup fails, closing a host socket fails the handoff.
pub(crate) fn start_host_proxy_bridges(bridges: Vec<HostProxyBridge>) {
    let mut startup_stderr = None;
    let result: io::Result<()> = bridges
        .into_iter()
        .enumerate()
        .try_for_each(|(index, bridge)| {
            drop(bridge.sandbox_control);
            if index == 0 {
                // Reuse the slot freed above for diagnostics, even at the FD limit.
                // The child already inherited its stdio; detach ours before starting any worker.
                startup_stderr = io::stderr()
                    .as_fd()
                    .try_clone_to_owned()
                    .ok()
                    .map(File::from);
                detach_bridge_stdio()?;
            }
            let control_fd = bridge.host_control.as_raw_fd();
            let token = bridge.attribution_token.clone();
            let (ready, initialized) = mpsc::channel();
            let worker = std::thread::Builder::new()
                .name("codex-proxy".to_string())
                .spawn(move || {
                    // SAFETY: this new thread owns no FDs. The supervisor holds the socket
                    // until ready and its own descriptor table is unaffected.
                    let control = unsafe { private_bridge_control(control_fd)? };
                    ready.send(()).map_err(io::Error::other)?;
                    run_host_bridge(bridge.endpoint, bridge.routing, control, token)
                })?;
            if initialized.recv().is_ok() {
                return Ok(());
            }

            // Reclaim the failed worker's task slot before falling back on hosts that
            // prohibit private FD tables.
            let _ = worker.join();
            std::thread::Builder::new()
                .name("codex-proxy".to_string())
                .spawn(move || {
                    run_host_bridge(
                        bridge.endpoint,
                        bridge.routing,
                        bridge.host_control,
                        bridge.attribution_token,
                    )
                })?;
            Ok(())
        });
    if let (Err(err), Some(mut stderr)) = (result, startup_stderr) {
        let _ = writeln!(stderr, "failed to start host proxy bridges: {err}");
    }
}

pub(crate) fn prepare_host_proxy_route_spec(
    context: &ManagedNetworkSandboxContext,
    routing: ProxyRouting,
) -> io::Result<(String, Vec<HostProxyBridge>)> {
    // The outer supervisor holds the upstream credential and host sockets.
    codex_process_hardening::disable_process_dumping()?;
    let plan =
        extract_attribution_token_and_plan(std::env::vars().collect(), &context.loopback_ports);
    // SAFETY: bubblewrap and the host bridge threads have not been started yet.
    unsafe {
        std::env::remove_var(PROXY_ATTRIBUTION_TOKEN_ENV_KEY);
    }

    let (attribution_token, plan) = plan?;
    if routing == ProxyRouting::TransparentTcp && context.loopback_ports.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "transparent TCP proxy endpoint is outside the managed sandbox context",
        ));
    }
    if plan.routes.is_empty() && !context.loopback_ports.is_empty() {
        let message = if plan.has_proxy_config {
            "managed proxy mode requires a proxy endpoint on an allowed loopback port"
        } else {
            "managed proxy mode requires proxy environment variables"
        };
        return Err(io::Error::new(io::ErrorKind::InvalidInput, message));
    }

    let mut bridges = BTreeMap::new();
    let mut routes = Vec::with_capacity(plan.routes.len());
    for route in plan.routes {
        let bridge = match bridges.entry(route.endpoint) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let (host, sandbox) = UnixStream::pair()?;
                entry.insert(HostProxyBridge {
                    endpoint: route.endpoint,
                    routing,
                    host_control: UnixStream::from(move_fd_above_stdio(host.into())?),
                    sandbox_control: File::from(move_fd_above_stdio(sandbox.into())?),
                    attribution_token: attribution_token.clone(),
                })
            }
        };
        routes.push(ProxyRouteEntry {
            env_key: route.env_key,
            control_fd: bridge.sandbox_control.as_raw_fd(),
        });
    }

    let spec = serde_json::to_string(&ProxyRouteSpec { routes }).map_err(io::Error::other)?;
    Ok((spec, bridges.into_values().collect()))
}

fn extract_attribution_token_and_plan(
    mut env: HashMap<String, String>,
    loopback_ports: &[u16],
) -> io::Result<(Option<String>, ProxyRoutePlan)> {
    let attribution_token = env.remove(PROXY_ATTRIBUTION_TOKEN_ENV_KEY);
    let plan = plan_proxy_routes(&env, loopback_ports)?;
    Ok((attribution_token, plan))
}

pub(crate) fn activate_proxy_routes_in_netns(
    serialized_spec: &str,
    context: &ManagedNetworkSandboxContext,
) -> io::Result<Option<SocketAddr>> {
    let spec: ProxyRouteSpec = serde_json::from_str(serialized_spec).map_err(io::Error::other)?;

    if spec.routes.is_empty() != context.loopback_ports.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "proxy routes do not match the managed loopback port policy",
        ));
    }

    let mut local_port_by_control = BTreeMap::new();
    for route in &spec.routes {
        if local_port_by_control.contains_key(&route.control_fd) {
            continue;
        }
        if route.control_fd <= libc::STDERR_FILENO {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "proxy bootstrap channel must not use standard descriptors",
            ));
        }
        // SAFETY: F_GETFD takes only a descriptor, with no pointer arguments;
        // an invalid inherited descriptor returns EBADF.
        let flags = unsafe { libc::fcntl(route.control_fd, libc::F_GETFD) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the outer helper left this descriptor open across exec, which
        // discarded its Rust owner. F_GETFD above confirmed it is still valid.
        // The map ensures each descriptor is claimed once, even for proxy aliases.
        let mut control = unsafe { UnixStream::from_raw_fd(route.control_fd) };
        // SAFETY: F_SETFD takes integer flags, not a pointer; `control` owns the
        // live descriptor throughout the call.
        if unsafe { libc::fcntl(control.as_raw_fd(), libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        control.set_read_timeout(Some(HANDOFF_TIMEOUT))?;
        let listener = bind_local_loopback_listener()?;
        let local_port = listener.local_addr()?.port();
        send_listener(&control, &listener)?;
        let mut ready = [0_u8; 1];
        control.read_exact(&mut ready)?;
        if ready != [HOST_BRIDGE_READY] {
            return Err(io::Error::other("host bridge did not accept its listener"));
        }
        // Loop scope closes both descriptors, leaving only the host's listener.
        // Neither can reach the namespace reaper or the untrusted command.
        local_port_by_control.insert(route.control_fd, local_port);
    }

    let mut socks_bridge = None;
    for route in spec.routes {
        let Some(local_port) = local_port_by_control.get(&route.control_fd) else {
            return Err(io::Error::other("missing proxy listener port"));
        };
        let original_value = std::env::var(&route.env_key).map_err(|_| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("missing proxy env key {}", route.env_key),
            )
        })?;
        let Some(rewritten) = rewrite_proxy_env_value(&original_value, *local_port) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("could not rewrite proxy URL for env key {}", route.env_key),
            ));
        };
        if route.env_key == "ALL_PROXY"
            && Url::parse(&rewritten).is_ok_and(|url| matches!(url.scheme(), "socks5h" | "socks5"))
        {
            socks_bridge = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, *local_port)));
        }
        // SAFETY: this helper process is single-threaded at this point, and
        // env mutation happens before execing the user command.
        unsafe {
            std::env::set_var(route.env_key, rewritten);
        }
    }

    Ok(socks_bridge)
}

/// Each connection worker holds a permit until it exits.
pub(super) struct ConnectionSlots(Arc<Semaphore>);

impl ConnectionSlots {
    pub(super) fn new() -> Self {
        const MAX_CONNECTIONS: usize = 128;
        Self(Arc::new(Semaphore::new(MAX_CONNECTIONS)))
    }

    pub(super) fn spawn(&self, routing: ProxyRouting, serve: impl FnOnce() + Send + 'static) {
        // Wait in the accept loop, before allocating another thread or upstream socket.
        let permit = match routing {
            ProxyRouting::TransparentTcp => self.0.acquire_arc_blocking(),
            ProxyRouting::Explicit => match self.0.try_acquire_arc() {
                Some(permit) => permit,
                None => return,
            },
        };
        let _ = std::thread::Builder::new().spawn(move || {
            let _permit = permit;
            serve();
        });
    }
}

fn run_host_bridge(
    endpoint: SocketAddr,
    routing: ProxyRouting,
    mut control: UnixStream,
    attribution_token: Option<String>,
) -> io::Result<()> {
    // The listener stays in the sandbox network namespace. Connections to the
    // upstream proxy are opened here in the host network namespace.
    let listener = receive_listener(&control)?;
    control.write_all(&[HOST_BRIDGE_READY])?;
    drop(control);

    let slots = ConnectionSlots::new();
    loop {
        let client_stream = match listener.accept() {
            Ok((stream, _)) => stream,
            // Keep the listener available when descriptor pressure subsides.
            Err(err) if matches!(err.raw_os_error(), Some(libc::EMFILE | libc::ENFILE)) => {
                std::thread::sleep(Duration::from_millis(/*millis*/ 100));
                continue;
            }
            Err(err) => return Err(err),
        };
        let attribution_token = attribution_token.clone();
        slots.spawn(routing, move || {
            let mut tcp_stream = match TcpStream::connect(endpoint) {
                Ok(stream) => stream,
                Err(_) => return,
            };
            if let Some(attribution_token) = attribution_token
                && write_attribution_frame(&mut tcp_stream, &attribution_token).is_err()
            {
                // The shared ingress must reject unauthenticated connections; do not forward
                // application bytes if this bridge cannot prove the exec attribution first.
                return;
            }
            let _ = proxy_bidirectional(tcp_stream, client_stream);
        });
    }
}

fn bind_local_loopback_listener() -> io::Result<TcpListener> {
    match TcpListener::bind((Ipv4Addr::LOCALHOST, 0)) {
        Ok(listener) => Ok(listener),
        Err(bind_err) => {
            let should_retry_after_lo_up = matches!(
                bind_err.raw_os_error(),
                Some(errno) if errno == libc::EADDRNOTAVAIL || errno == libc::ENETUNREACH
            );
            if !should_retry_after_lo_up {
                return Err(bind_err);
            }

            ensure_loopback_interface_up()?;
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        }
    }
}

pub(super) fn ensure_loopback_interface_up() -> io::Result<()> {
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }

    let mut ifreq = unsafe { std::mem::zeroed::<libc::ifreq>() };
    for (index, byte) in LOOPBACK_INTERFACE_NAME.iter().copied().enumerate() {
        ifreq.ifr_name[index] = byte as libc::c_char;
    }

    let read_flags_result =
        unsafe { libc::ioctl(fd, libc::SIOCGIFFLAGS as libc::Ioctl, &mut ifreq) };
    if read_flags_result < 0 {
        let err = io::Error::last_os_error();
        let _ = close_fd(fd);
        return Err(err);
    }

    let current_flags = unsafe { ifreq.ifr_ifru.ifru_flags };
    let up_flag = libc::IFF_UP as libc::c_short;
    if (current_flags & up_flag) != up_flag {
        ifreq.ifr_ifru.ifru_flags = current_flags | up_flag;
        let set_flags_result =
            unsafe { libc::ioctl(fd, libc::SIOCSIFFLAGS as libc::Ioctl, &ifreq) };
        if set_flags_result < 0 {
            let err = io::Error::last_os_error();
            let _ = close_fd(fd);
            return Err(err);
        }
    }

    let mut addr_req = unsafe { std::mem::zeroed::<libc::ifreq>() };
    for (index, byte) in LOOPBACK_INTERFACE_NAME.iter().copied().enumerate() {
        addr_req.ifr_name[index] = byte as libc::c_char;
    }
    let loopback_addr = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr {
            s_addr: libc::htonl(libc::INADDR_LOOPBACK),
        },
        sin_zero: [0; 8],
    };
    unsafe {
        addr_req.ifr_ifru.ifru_addr =
            *(&loopback_addr as *const libc::sockaddr_in as *const libc::sockaddr);
    }
    let set_addr_result = unsafe { libc::ioctl(fd, libc::SIOCSIFADDR as libc::Ioctl, &addr_req) };
    if set_addr_result < 0 {
        let err = io::Error::last_os_error();
        let allow_existing_or_immutable_addr =
            matches!(err.raw_os_error(), Some(libc::EEXIST | libc::EPERM));
        if !allow_existing_or_immutable_addr {
            let _ = close_fd(fd);
            return Err(err);
        }
    }

    close_fd(fd)
}

pub(super) fn proxy_bidirectional(upstream: TcpStream, client: TcpStream) -> io::Result<()> {
    let (upload_done, upload) = mpsc::channel();
    let (download_done, download) = mpsc::channel();
    std::thread::scope(|scope| {
        let response = std::thread::Builder::new().spawn_scoped(scope, || {
            copy_and_shutdown(&upstream, &client, download_done, upload)
        })?;
        let request = copy_and_shutdown(&client, &upstream, upload_done, download);
        response
            .join()
            .map_err(|_| io::Error::other("bridge thread panicked"))??;
        request
    })
}

fn copy_and_shutdown(
    mut source: &TcpStream,
    mut destination: &TcpStream,
    done: mpsc::Sender<()>,
    peer: mpsc::Receiver<()>,
) -> io::Result<()> {
    let result = io::copy(&mut source, &mut destination);
    let _ = destination.shutdown(Shutdown::Write);
    let _ = done.send(());
    // Let the other direction flush queued bytes. A stalled peer must still release the permit.
    if result.is_err()
        && peer.recv_timeout(Duration::from_secs(1)) == Err(mpsc::RecvTimeoutError::Timeout)
    {
        let _ = source.shutdown(Shutdown::Both);
        let _ = destination.shutdown(Shutdown::Both);
    }
    result.map(|_| ())
}

#[cfg(test)]
#[path = "proxy_routing_tests.rs"]
mod tests;
