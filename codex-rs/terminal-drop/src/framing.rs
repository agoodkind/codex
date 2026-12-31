//! [ag] Separate terminal drop and palette reports from ordinary input.

use std::io;
use std::time::Duration;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct Framer {
    prefix: Vec<u8>,
    pasting: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    Input(&'a [u8]),
    Drop(&'a [u8]),
    Color { slot: u8, rgb: &'a [u8] },
    SchemeChanged,
    SchemeReporting(u8),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    AltBracket,
}

pub const MAX_PREFIX: usize = 8192;
pub const PASTE: &[u8] = b"\x1b[200~";
pub const END: &[u8] = b"\x1b[201~";
const OSC: &[u8] = b"\x1b]";
const REPORTS: &[&[u8]] = &[b"\x1b[?997;1n", b"\x1b[?997;2n", b"\x1b[?2031;"];

impl Framer {
    pub fn pending(&self) -> &[u8] {
        &self.prefix
    }

    pub fn can_query_palette(&self) -> bool {
        !self.pasting && self.prefix.is_empty()
    }

    // Match crossterm's ambiguity window for Escape and Alt+].
    pub fn timeout(&self) -> Option<Duration> {
        match self.prefix.as_slice() {
            b"\x1b" | OSC if !self.pasting => Some(Duration::from_millis(20)),
            prefix if prefix.starts_with(OSC) && !self.pasting => Some(Duration::from_secs(2)),
            _ => None,
        }
    }

    pub fn expire(&mut self) -> Option<Key> {
        match std::mem::take(&mut self.prefix).as_slice() {
            b"\x1b" => Some(Key::Escape),
            OSC => Some(Key::AltBracket),
            _ => None,
        }
    }

    pub fn decode(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(Frame<'_>) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut input = std::mem::take(&mut self.prefix);
        input.extend_from_slice(bytes);
        let mut rest = input.as_slice();
        while !rest.is_empty() {
            if rest[0] != 0x1b {
                let len = rest.iter().position(|&b| b == 0x1b).unwrap_or(rest.len());
                emit(Frame::Input(&rest[..len]))?;
                rest = &rest[len..];
                continue;
            }
            // Keep bracketed paste opaque even when it contains a complete drop report.
            let marker = if self.pasting { END } else { PASTE };
            if rest.starts_with(marker) {
                self.pasting = !self.pasting;
                emit(Frame::Input(marker))?;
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
                    if len != 0
                        && let Some(frame) = osc(&body[..end])
                    {
                        emit(frame)?;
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
                    emit(report)?;
                    rest = &rest[len..];
                    continue;
                }
            }
            // Pass other escape sequences to crossterm with their following bytes.
            let len = rest[1..]
                .iter()
                .position(|&b| b == 0x1b)
                .map_or(rest.len(), |i| i + 1);
            emit(Frame::Input(&rest[..len]))?;
            rest = &rest[len..];
        }
        if rest.len() > MAX_PREFIX {
            // Let crossterm discard oversized replies up to their terminator.
            emit(Frame::Input(rest))?;
        } else {
            self.prefix.extend_from_slice(rest);
        }
        Ok(())
    }
}

fn osc(body: &[u8]) -> Option<Frame<'_>> {
    if let Some(frame) = body.strip_prefix(b"72;") {
        Some(Frame::Drop(frame))
    } else if let [b'1', slot @ (b'0' | b'1'), b';', rgb @ ..] = body {
        Some(Frame::Color {
            slot: 10 + *slot - b'0',
            rgb,
        })
    } else {
        None
    }
}

fn color_report(bytes: &[u8]) -> Option<(Frame<'_>, usize)> {
    if bytes.starts_with(REPORTS[0]) || bytes.starts_with(REPORTS[1]) {
        return Some((Frame::SchemeChanged, REPORTS[0].len()));
    }
    if let Some([status @ b'0'..=b'4', b'$', b'y', ..]) = bytes.strip_prefix(REPORTS[2]) {
        return Some((Frame::SchemeReporting(status - b'0'), 11));
    }
    None
}
