//! [ag] Read drop reports before crossterm discards unknown OSC replies.
//! The broker stops its normal reader while this reader owns terminal input.

use super::event_stream::TerminalInput;
use super::palette_source::PaletteSource;
use crate::image_drop;
use codex_terminal_drop::framing::Frame;
use codex_terminal_drop::framing::Framer;
use codex_terminal_drop::framing::Key;
use codex_terminal_drop::framing::MAX_PREFIX;
use crossterm::event::Event;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use crossterm::event::TerminalEvent;
use crossterm::style::Color;
use std::collections::VecDeque;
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

#[derive(Default)]
struct Decoder {
    framer: Framer,
    queue: VecDeque<Input>,
}

impl Decoder {
    fn replay(queue: &mut VecDeque<Input>, bytes: &[u8]) -> io::Result<()> {
        crossterm::event::buffer_input(bytes)?;
        while let Some(event) = crossterm::event::try_read() {
            queue.push_back(Input::Event(event));
        }
        Ok(())
    }

    fn expire(&mut self) {
        let key = match self.framer.expire() {
            Some(Key::Escape) => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            Some(Key::AltBracket) => KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT),
            None => return,
        };
        self.queue.push_back(Input::Event(Event::Key(key)));
    }

    fn feed(&mut self, bytes: &[u8], palette: Option<&mut PaletteSource>) -> io::Result<()> {
        self.decode(bytes, palette, Self::replay)
    }

    fn decode(
        &mut self,
        bytes: &[u8],
        mut palette: Option<&mut PaletteSource>,
        mut replay: impl FnMut(&mut VecDeque<Input>, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.framer.decode(bytes, |frame| {
            let report = match frame {
                Frame::Input(bytes) => return replay(&mut self.queue, bytes),
                Frame::Drop(frame) => {
                    self.queue.push_back(Input::ImageDrop(frame.to_vec()));
                    return Ok(());
                }
                Frame::Color { slot, rgb } => TerminalEvent::Color {
                    slot,
                    color: std::str::from_utf8(rgb).ok().and_then(Color::from_osc_rgb),
                },
                Frame::SchemeChanged => TerminalEvent::ColorSchemeChanged,
                Frame::SchemeReporting(status) => TerminalEvent::ColorSchemeReporting(status),
            };
            if let Some(source) = palette.as_deref_mut() {
                source.report(report);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_terminal_drop::framing::END;
    use codex_terminal_drop::framing::PASTE;
    use pretty_assertions::assert_eq;

    #[test]
    fn ag_fragmented_drop_reports_preserve_keyboard_input_and_paste() -> io::Result<()> {
        let frame = b"\x1b]72;t=M:x=2:y=6:o=1;image/png\x1b\\";
        let paste = [PASTE, frame, END].concat();
        let input = [paste.as_slice(), frame, b"a\x1b[<0;8;7M\x1b"].concat();
        let mut decoder = Decoder::default();
        let mut regular = Vec::new();
        for byte in input.chunks(1) {
            decoder.decode(byte, None, |_, bytes| {
                regular.extend_from_slice(bytes);
                Ok(())
            })?;
        }
        decoder.expire();
        assert_eq!(regular, [paste.as_slice(), b"a\x1b[<0;8;7M"].concat());
        let Some(Input::ImageDrop(drop)) = decoder.queue.pop_front() else {
            panic!("missing image drop")
        };
        assert_eq!(drop, b"t=M:x=2:y=6:o=1;image/png");
        assert!(
            matches!(decoder.queue.pop_front(), Some(Input::Event(Event::Key(key))) if key.code == KeyCode::Esc)
        );
        assert!(decoder.queue.is_empty());
        Ok(())
    }
}
