//! [ag] Each open chat uses a separate process because Claude verifies the socket owner's PID.

use super::wire;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_transport::claude::Peer;
use codex_app_server_transport::claude::check_directory;
use codex_app_server_transport::claude::process_start;
use codex_app_server_transport::claude::registry;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::net::UnixListener;
use tokio::net::UnixStream;
use tokio::time::timeout;
use uuid::Uuid;

pub(super) const FLAG: &str = "--codex-claude-inbox";

#[derive(Serialize, Deserialize)]
pub(super) enum Command {
    Register {
        id: Uuid,
        cwd: PathBuf,
        name: String,
        status: String,
    },
    Send {
        peer: Peer,
        id: Uuid,
        text: String,
        mode: String,
    },
    Receipt {
        peer: Peer,
        id: Uuid,
        status: String,
    },
}
#[derive(Serialize, Deserialize)]
pub(super) enum Event {
    Received(wire::Incoming),
    Sent(Uuid, Result<(), String>),
}

pub fn run_claude_inbox_if_requested() -> Result<bool> {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(FLAG)) {
        return Ok(false);
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(run())?;
    Ok(true)
}

fn socket_dir() -> Result<PathBuf> {
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    let default = PathBuf::from("/tmp/cc-socks");
    let dir = if default.exists() && check_directory(&default).is_err() {
        PathBuf::from(format!("/tmp/cc-socks-{uid}"))
    } else {
        default
    };
    if !dir.exists() {
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    check_directory(&dir)?;
    Ok(dir)
}

struct Registration {
    path: PathBuf,
    peer: Peer,
    started: i64,
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Ok(file) = fs::File::open(&self.path)
            && let Ok(peer) = serde_json::from_reader::<_, Peer>(file)
            && peer.session_id == self.peer.session_id
            && peer.proc_start == self.peer.proc_start
        {
            let _ = fs::remove_file(&self.path);
        }
        let _ = fs::remove_file(&self.peer.messaging_socket_path);
    }
}

impl Registration {
    fn publish(&self) -> Result<()> {
        let mut data = serde_json::to_value(&self.peer)?;
        let now = chrono::Utc::now().timestamp_millis();
        data["kind"] = "interactive".into();
        data["version"] = env!("CARGO_PKG_VERSION").into();
        data["startedAt"] = self.started.into();
        data["nameSource"] = "user".into();
        data["nameSince"] = self.started.into();
        data["updatedAt"] = now.into();
        data["statusUpdatedAt"] = now.into();
        data["peerFeatures"] = serde_json::json!([]);
        #[cfg(target_os = "macos")]
        {
            data["pidDomain"] = "darwin".into();
        }
        #[cfg(target_os = "linux")]
        {
            data["pidDomain"] = fs::read_link("/proc/self/ns/pid")?
                .to_string_lossy()
                .as_ref()
                .into();
        }
        let mut file =
            tempfile::NamedTempFile::new_in(self.path.parent().context("Missing registry")?)?;
        serde_json::to_writer(&mut file, &data)?;
        file.persist(&self.path)?;
        Ok(())
    }
}

fn verify(stream: &UnixStream, dir: &Path) -> Result<Peer> {
    let creds = stream.peer_cred()?;
    // SAFETY: geteuid takes no arguments.
    ensure!(
        creds.uid() == unsafe { libc::geteuid() },
        "Wrong socket owner"
    );
    Ok(Peer::read(dir, creds.pid().context("Missing peer PID")?)?)
}

async fn receive(socket: UnixStream, dir: &Path, target: Uuid) -> Result<Option<wire::Incoming>> {
    let peer = verify(&socket, dir)?;
    let mut reader = BufReader::new(socket.take(wire::LIMIT as u64 + 1));
    let mut line = String::new();
    // Claude opens and closes a connection to check whether an inbox is live.
    if reader.read_line(&mut line).await? == 0 {
        return Ok(None);
    }
    ensure!(
        line.ends_with('\n') && line.len() <= wire::LIMIT,
        "Invalid line length"
    );
    let frame: Value = serde_json::from_str(&line)?;
    wire::parse(frame, peer, target).map(Some)
}

async fn write_frame(dir: &Path, peer: &Peer, frame: Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(&frame)?;
    bytes.push(b'\n');
    ensure!(
        bytes.len() <= wire::LIMIT,
        "Message exceeds Claude's line limit"
    );
    let mut socket = UnixStream::connect(&peer.messaging_socket_path).await?;
    let current = verify(&socket, dir)?;
    ensure!(
        peer.pid == current.pid
            && peer.proc_start == current.proc_start
            && peer.session_id == current.session_id
            && peer.messaging_socket_path == current.messaging_socket_path,
        "Claude session changed"
    );
    socket.write_all(&bytes).await?;
    socket.shutdown().await?;
    Ok(())
}

async fn transmit(dir: &Path, peer: &Peer, frame: Value) -> Result<()> {
    timeout(Duration::from_secs(5), write_frame(dir, peer, frame))
        .await
        .context("Claude send timed out. Delivery is unknown.")?
}

fn report(event: Event) -> Result<()> {
    let mut output = std::io::stdout().lock();
    serde_json::to_writer(&mut output, &event)?;
    writeln!(output)?;
    Ok(())
}

async fn run() -> Result<()> {
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let first = input.next_line().await?.context("Missing registration")?;
    let Command::Register {
        id,
        cwd,
        name,
        status,
    } = serde_json::from_str(&first)?
    else {
        anyhow::bail!("Expected registration");
    };
    let dir = registry()?;
    let pid = std::process::id() as i32;
    let path = dir.join(format!("{pid}.json"));
    ensure!(
        !path.try_exists()?,
        "An existing session already uses this PID"
    );
    let socket = socket_dir()?.join(format!("{pid}.sock"));
    let start = process_start(pid)?;
    let listener = UnixListener::bind(&socket)?;
    let mut registration = Registration {
        path,
        started: chrono::Utc::now().timestamp_millis(),
        peer: Peer {
            pid,
            session_id: id,
            proc_start: start,
            messaging_socket_path: socket,
            peer_protocol: 1,
            cwd,
            name: Some(name),
            entrypoint: Some("codex".into()),
            status: Some(status),
        },
    };
    fs::set_permissions(
        &registration.peer.messaging_socket_path,
        fs::Permissions::from_mode(0o600),
    )?;
    registration.publish()?;
    let mut reads = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            line = input.next_line() => {
                let Some(line) = line? else { break };
                match serde_json::from_str(&line)? {
                    Command::Register { name, status, .. } => {
                        registration.peer.name = Some(name);
                        registration.peer.status = Some(status);
                        registration.publish()?;
                    }
                    Command::Send { peer, id, text, mode } => {
                        let frame = wire::message(&registration.peer, &peer, id, &text, &mode);
                        let result = transmit(&dir, &peer, frame).await.map_err(|err| err.to_string());
                        report(Event::Sent(id, result))?;
                    }
                    Command::Receipt { peer, id, status } => {
                        let frame = wire::receipt(&registration.peer, &peer, id, &status);
                        if let Err(err) = transmit(&dir, &peer, frame).await {
                            eprintln!("Claude receipt failed: {err}");
                        }
                    }
                }
            }
            result = listener.accept(), if reads.len() < 16 => {
                let (stream, _) = result?;
                let directory = dir.clone();
                reads.spawn(async move {
                    timeout(Duration::from_secs(30), receive(stream, &directory, id)).await?
                });
            }
            Some(result) = reads.join_next(), if !reads.is_empty() => {
                match result? {
                    Ok(Some(message)) => report(Event::Received(message))?,
                    Ok(None) => {}
                    Err(err) => eprintln!("Rejected Claude message: {err}"),
                }
            }
        }
    }
    Ok(())
}
