//! [ag] Read drop reports before crossterm discards unknown OSC replies.
//! The broker stops its normal reader while this reader owns terminal input.

use super::event_stream::TerminalInput;
use super::palette_source::PaletteSource;
use crate::image_drop;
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
use std::time::Duration;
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
        reader.decoder.replay(&[])?;
        send(image_drop::ENABLE)?;
        reader.enabled = true;
        Ok(reader)
    }

    pub(super) fn disable(&mut self) -> io::Result<()> {
        if self.enabled {
            send(image_drop::DISABLE)?;
            self.enabled = false;
            crossterm::event::buffer_input(&self.decoder.prefix)?;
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
                && !self.decoder.pasting
                && self.decoder.prefix.is_empty()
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
            let mut bytes = [0; 8192];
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
    prefix: Vec<u8>,
    pasting: bool,
    queue: VecDeque<Input>,
}

const PASTE: &[u8] = b"\x1b[200~";
const END: &[u8] = b"\x1b[201~";
const OSC: &[u8] = b"\x1b]";
const REPORTS: &[&[u8]] = &[b"\x1b[?997;1n", b"\x1b[?997;2n", b"\x1b[?2031;"];

impl Decoder {
    fn replay(&mut self, bytes: &[u8]) -> io::Result<()> {
        crossterm::event::buffer_input(bytes)?;
        while let Some(event) = crossterm::event::try_read() {
            self.queue.push_back(Input::Event(event));
        }
        Ok(())
    }

    // Match crossterm's ambiguity window for Escape and Alt+].
    fn timeout(&self) -> Option<Duration> {
        match self.prefix.as_slice() {
            b"\x1b" | OSC if !self.pasting => Some(Duration::from_millis(20)),
            prefix if prefix.starts_with(OSC) && !self.pasting => Some(Duration::from_secs(2)),
            _ => None,
        }
    }

    fn expire(&mut self) {
        let bytes = std::mem::take(&mut self.prefix);
        let key = match bytes.as_slice() {
            b"\x1b" => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            OSC => KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT),
            _ => return,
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
        mut replay: impl FnMut(&mut Self, &[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut input = std::mem::take(&mut self.prefix);
        input.extend_from_slice(bytes);
        let mut rest = input.as_slice();
        while !rest.is_empty() {
            if rest[0] != 0x1b {
                let len = rest.iter().position(|&b| b == 0x1b).unwrap_or(rest.len());
                replay(self, &rest[..len])?;
                rest = &rest[len..];
                continue;
            }
            // Keep bracketed paste opaque even when it contains a complete drop report.
            let marker = if self.pasting { END } else { PASTE };
            if rest.starts_with(marker) {
                self.pasting = !self.pasting;
                replay(self, marker)?;
                rest = &rest[marker.len()..];
                continue;
            }
            if marker.starts_with(rest) {
                break;
            }
            if !self.pasting {
                if let Some(body) = rest.strip_prefix(OSC)
                    && body.first().is_none_or(u8::is_ascii_digit)
                {
                    let Some(end) = body.iter().position(|b| matches!(b, 7 | 27)) else {
                        break;
                    };
                    if body[end..] == [27] {
                        break;
                    }
                    let len = if body[end] == 7 {
                        1
                    } else if body[end + 1] == b'\\' {
                        2
                    } else {
                        0
                    };
                    if len != 0 {
                        self.osc(&body[..end], palette.as_deref_mut());
                    }
                    rest = &body[end + len..];
                    continue;
                }
                if REPORTS
                    .iter()
                    .any(|report| report.starts_with(rest) && rest.len() < report.len())
                {
                    break;
                }
                if rest.starts_with(REPORTS[2]) && rest.len() < 11 {
                    break;
                }
                if let Some((report, len)) = color_report(rest) {
                    if let Some(source) = palette.as_deref_mut() {
                        source.report(report);
                    }
                    rest = &rest[len..];
                    continue;
                }
            }
            // Pass other escape sequences to crossterm with their following bytes.
            let len = rest[1..]
                .iter()
                .position(|&b| b == 0x1b)
                .map_or(rest.len(), |i| i + 1);
            replay(self, &rest[..len])?;
            rest = &rest[len..];
        }
        if rest.len() > 8192 {
            // Let crossterm discard oversized replies up to their terminator.
            replay(self, rest)?;
        } else {
            self.prefix.extend_from_slice(rest);
        }
        Ok(())
    }

    fn osc(&mut self, body: &[u8], palette: Option<&mut PaletteSource>) {
        if let Some(frame) = body.strip_prefix(b"72;") {
            self.queue.push_back(Input::ImageDrop(frame.to_vec()));
        } else if let [b'1', slot @ (b'0' | b'1'), b';', rgb @ ..] = body
            && let Some(source) = palette
        {
            source.report(TerminalEvent::Color {
                slot: 10 + *slot - b'0',
                color: std::str::from_utf8(rgb).ok().and_then(Color::from_osc_rgb),
            });
        }
    }
}

fn color_report(bytes: &[u8]) -> Option<(TerminalEvent, usize)> {
    if bytes.starts_with(REPORTS[0]) || bytes.starts_with(REPORTS[1]) {
        return Some((TerminalEvent::ColorSchemeChanged, REPORTS[0].len()));
    }
    if let Some([status @ b'0'..=b'4', b'$', b'y', ..]) = bytes.strip_prefix(REPORTS[2]) {
        return Some((TerminalEvent::ColorSchemeReporting(status - b'0'), 11));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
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
