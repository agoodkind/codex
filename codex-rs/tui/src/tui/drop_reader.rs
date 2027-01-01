//! [ag] Read drop reports before crossterm discards unknown OSC replies.
//! The broker stops its normal reader while this reader owns terminal input.

use super::event_stream::TerminalInput;
use super::palette_source::PaletteSource;
use crate::image_drop;
use codex_terminal_drop::framing::MAX_PREFIX;
use crossterm::event::Event;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::io::Read;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;
use tokio::io::unix::AsyncFd;
use tokio::signal::unix::Signal;
use tokio::signal::unix::SignalKind;
use tokio::time::Sleep;

mod decoder; // [ag]
use decoder::Decoder;

type Input = TerminalInput<Event>;

pub(super) struct DropReader {
    tty: AsyncFd<File>,
    resize: Signal,
    decoder: Decoder,
    deadline: Option<Pin<Box<Sleep>>>,
    enabled: bool,
}

fn send(bytes: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(bytes)?;
    out.flush()
}

impl DropReader {
    pub(super) fn open() -> io::Result<Self> {
        // macOS cannot register /dev/tty with kqueue. Reopen the actual terminal
        // to use nonblocking reads without changing stdin or stdout flags.
        let mut name = [0u8; libc::PATH_MAX as usize];
        // SAFETY: ttyname_r writes at most name.len() bytes and terminates a successful result.
        let status =
            unsafe { libc::ttyname_r(libc::STDIN_FILENO, name.as_mut_ptr().cast(), name.len()) };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status));
        }
        let path = std::ffi::CStr::from_bytes_until_nul(&name).map_err(io::Error::other)?;
        let tty = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(OsStr::from_bytes(path.to_bytes()))?;
        let mut reader = Self {
            tty: AsyncFd::new(tty)?,
            resize: tokio::signal::unix::signal(SignalKind::window_change())?,
            decoder: Decoder::default(),
            deadline: None,
            enabled: false,
        };
        // Collect events the previous stream decoded just before it stopped.
        Decoder::replay(&mut reader.decoder.queue, &[])?;
        send(image_drop::ENABLE)?;
        reader.enabled = true;
        Ok(reader)
    }

    pub(super) fn disable(&mut self) -> io::Result<()> {
        if self.enabled {
            send(image_drop::DISABLE)?;
            self.enabled = false;
            crossterm::event::buffer_input(self.decoder.framer.pending())?;
        }
        Ok(())
    }

    pub(super) fn drain(&mut self) -> impl Iterator<Item = Input> + '_ {
        self.decoder
            .queue
            .drain(..)
            .filter(|e| matches!(e, Input::Event(_)))
    }

    pub(super) fn poll_next(
        &mut self,
        cx: &mut Context<'_>,
        mut palette: Option<&mut PaletteSource>,
    ) -> Poll<Option<io::Result<Input>>> {
        loop {
            if let Some(input) = self.decoder.queue.pop_front() {
                return Poll::Ready(Some(Ok(input)));
            }
            if self.resize.poll_recv(cx).is_ready() {
                let (cols, rows) = crossterm::terminal::size()?;
                return Poll::Ready(Some(Ok(Input::Event(Event::Resize(cols, rows)))));
            }
            if let Some(source) = palette.as_deref_mut()
                && self.decoder.framer.can_query_palette()
            {
                source.query(/*raw_reader*/ true);
            }
            let mut ready = match self.tty.poll_read_ready(cx)? {
                Poll::Ready(ready) => ready,
                Poll::Pending => {
                    if let Some(timer) = &mut self.deadline
                        && timer.as_mut().poll(cx).is_ready()
                    {
                        self.deadline = None;
                        self.decoder.expire();
                        continue;
                    }
                    return Poll::Pending;
                }
            };
            let mut bytes = [0; MAX_PREFIX];
            let Ok(read) = ready.try_io(|fd| fd.get_ref().read(&mut bytes)) else {
                continue;
            };
            let count = read?;
            if count == 0 {
                return Poll::Ready(None);
            }
            self.decoder.feed(&bytes[..count], palette.as_deref_mut())?;
            self.deadline = self
                .decoder
                .framer
                .timeout()
                .map(|d| Box::pin(tokio::time::sleep(d)));
        }
    }
}

impl Drop for DropReader {
    fn drop(&mut self) {
        if let Err(err) = self.disable() {
            tracing::warn!(%err, "Could not disable terminal image drops");
        }
    }
}
