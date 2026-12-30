//! [ag] Read live Claude Code inbox registrations for this operating system user.

use serde::Deserialize;
use serde::Serialize;
use std::fs;
use std::io;
use std::io::Read;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::path::PathBuf;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Peer {
    pub pid: i32,
    pub session_id: Uuid,
    pub proc_start: String,
    pub messaging_socket_path: PathBuf,
    pub peer_protocol: u32,
    pub cwd: PathBuf,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub entrypoint: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

pub fn registry() -> io::Result<PathBuf> {
    let root = match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(path) => PathBuf::from(path),
        None => std::env::home_dir()
            .ok_or_else(|| io::Error::other("Cannot find the home directory"))?
            .join(".claude"),
    };
    let dir = root.join("sessions");
    check_directory(&dir)?;
    Ok(dir)
}

pub fn check_directory(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    // SAFETY: geteuid takes no arguments.
    if !path.is_absolute()
        || !info.is_dir()
        || info.uid() != unsafe { libc::geteuid() }
        || info.mode() & 0o077 != 0
    {
        return Err(io::Error::other(format!(
            "Expected a private directory owned by this user at {}",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn process_start(pid: i32) -> io::Result<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: proc_pidinfo writes the requested BSD record into a buffer of that exact size.
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: The kernel initialized every field of the returned record.
    let seconds = unsafe { info.assume_init() }.pbi_start_tvsec as i64;
    let date = time::OffsetDateTime::from_unix_timestamp(seconds).map_err(io::Error::other)?;
    let week = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    Ok(format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}",
        week[date.weekday().number_days_from_monday() as usize],
        month[date.month() as usize - 1],
        date.day(),
        date.hour(),
        date.minute(),
        date.second(),
        date.year()
    ))
}

#[cfg(target_os = "linux")]
pub fn process_start(pid: i32) -> io::Result<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
    // Field 22 counts clock ticks since boot. The command in field 2 may contain spaces.
    stat.rsplit_once(')')
        .and_then(|(_, fields)| fields.split_whitespace().nth(19))
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("Missing process start time"))
}

impl Peer {
    pub fn label(&self) -> String {
        self.name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .map(|name| name.chars().filter(|c| !c.is_control()).take(100).collect())
            .unwrap_or_else(|| format!("claude-{}", self.pid))
    }

    pub fn read(dir: &Path, pid: i32) -> io::Result<Self> {
        if pid <= 0 {
            return Err(io::Error::other("Invalid process ID"));
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join(format!("{pid}.json")))?;
        let info = file.metadata()?;
        // SAFETY: geteuid takes no arguments.
        let user = unsafe { libc::geteuid() };
        if !info.is_file() || info.uid() != user || info.mode() & 0o022 != 0 || info.len() > 65536 {
            return Err(io::Error::other("Invalid session file"));
        }
        let peer: Self = serde_json::from_reader(file.take(65536))?;
        let path = &peer.messaging_socket_path;
        check_directory(
            path.parent()
                .ok_or_else(|| io::Error::other("Missing socket directory"))?,
        )?;
        let socket = fs::symlink_metadata(path)?;
        if peer.pid != pid
            || peer.peer_protocol != 1
            || peer.entrypoint.as_deref() == Some("codex")
            || !socket.file_type().is_socket()
            || socket.uid() != user
            || process_start(pid)? != peer.proc_start
        {
            return Err(io::Error::other("Claude session is unavailable"));
        }
        Ok(peer)
    }
}

pub fn sessions() -> io::Result<Vec<Peer>> {
    let dir = registry()?;
    let mut peers = Vec::new();
    for item in fs::read_dir(&dir)? {
        let item = item?;
        let name = item.file_name();
        if let Some(pid) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|s| s.parse().ok())
            && let Ok(peer) = Peer::read(&dir, pid)
        {
            peers.push(peer);
        }
    }
    peers.sort_by_key(|peer| peer.pid);
    Ok(peers)
}
