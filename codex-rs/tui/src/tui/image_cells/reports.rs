//! [ag] Windows Terminal reports cell dimensions through the existing input reader.
use super::Pixels;
use super::checked_pixels;
use crate::tui::TuiEvent;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

#[cfg(windows)]
pub(in crate::tui) static CURRENT: Report = Report(AtomicU32::new(0));

#[cfg(windows)]
pub(in crate::tui) fn request() {
    use std::io::Write;

    if !crate::tui::framed_paste_enabled()
        || crate::terminal_capabilities::images::detect_pet_image_support().protocol()
            != Some(crate::pets::ImageProtocol::Sixel)
    {
        return;
    }
    let mut output = std::io::stdout().lock();
    if let Err(error) = output.write_all(b"\x1b[16t").and_then(|()| output.flush()) {
        tracing::debug!(%error, "Could not request the terminal cell dimensions");
    }
}

// The reader and renderer share a single console. Publish both dimensions together.
pub(in crate::tui) struct Report(AtomicU32);

impl Report {
    pub(in crate::tui) fn update(&self, width: u16, height: u16) -> Option<TuiEvent> {
        let (width, height) = checked_pixels(width, height)?;
        let value = (width << 16) | height;
        (self.0.swap(value, Ordering::Relaxed) != value).then_some(TuiEvent::Draw)
    }

    pub(super) fn pixels(&self) -> Option<Pixels> {
        let value = self.0.load(Ordering::Relaxed);
        (value != 0).then_some((value >> 16, value & 0xffff))
    }
}

#[cfg(test)]
mod tests;
