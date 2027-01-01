use super::Input;
use super::PaletteSource;
use codex_terminal_drop::framing::Frame;
use codex_terminal_drop::framing::Framer;
use codex_terminal_drop::framing::Key;
use crossterm::event::Event;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use crossterm::event::TerminalEvent;
use crossterm::style::Color;
use std::collections::VecDeque;
use std::io;

#[derive(Default)]
pub(super) struct Decoder {
    pub(super) framer: Framer,
    pub(super) queue: VecDeque<Input>,
}

impl Decoder {
    pub(super) fn replay(queue: &mut VecDeque<Input>, bytes: &[u8]) -> io::Result<()> {
        crossterm::event::buffer_input(bytes)?;
        while let Some(event) = crossterm::event::try_read() {
            queue.push_back(Input::Event(event));
        }
        Ok(())
    }

    pub(super) fn expire(&mut self) {
        let key = match self.framer.expire() {
            Some(Key::Escape) => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            Some(Key::AltBracket) => KeyEvent::new(KeyCode::Char(']'), KeyModifiers::ALT),
            None => return,
        };
        self.queue.push_back(Input::Event(Event::Key(key)));
    }

    pub(super) fn feed(
        &mut self,
        bytes: &[u8],
        palette: Option<&mut PaletteSource>,
    ) -> io::Result<()> {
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
