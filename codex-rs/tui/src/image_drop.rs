//! [ag] Receive image copies over kitty's OSC 72 drag and drop protocol.
//! Keep the drop open until the composer owns its copies. On macOS, a file
//! URL may stop working as soon as the terminal acknowledges completion.

use crate::clipboard_paste::MAX_PASTED_IMAGE_BYTES;
use crate::clipboard_paste::PastedImages;
use crate::clipboard_paste::stage_images;
use crate::image_decode::decode_oriented;
use crate::image_decode::heif;
use anyhow::Context;
use anyhow::ensure;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use image::ImageFormat;
use image::ImageReader;
use ratatui::layout::Position;
use std::fs::File;
use std::io;
use std::io::BufReader;
use std::io::Read;
use std::io::Seek;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use tempfile::TempPath;
use url::Url;

pub(crate) const ENABLE: &[u8] =
    b"\x1b]72;t=a;text/uri-list image/png image/jpeg image/heic image/heif image/heiv\x1b\\";
pub(crate) const DISABLE: &[u8] = b"\x1b]72;t=A\x1b\\";
const MAX_LIST_BYTES: usize = 1024 * 1024;
const FILES: &str = "text/uri-list";

#[derive(Debug)]
pub(crate) enum Outcome {
    Pending,
    Started,
    Cancelled,
    Images(Vec<TempPath>),
    Error(String),
}

#[derive(Default)]
pub(crate) struct DropSession {
    offered: Option<(usize, &'static str)>,
    partial_offer: Option<(String, String)>,
    transfer: Option<Transfer>,
}

fn field<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    header
        .split(':')
        .filter_map(|s| s.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn cell(header: &str) -> Option<Position> {
    if !matches!(field(header, "t"), Some("m" | "M")) {
        return None;
    }
    Some(Position::new(
        field(header, "x")?.parse().ok()?,
        field(header, "y")?.parse().ok()?,
    ))
}

impl DropSession {
    pub(crate) fn position(&self, frame: &[u8]) -> Option<Position> {
        if let Some((header, _)) = &self.partial_offer {
            return cell(header);
        }
        cell(std::str::from_utf8(frame).ok()?.split(';').next()?)
    }

    pub(crate) fn finish(&mut self, accepted: bool, write: &mut impl Write) -> io::Result<()> {
        self.partial_offer = None;
        self.offered = None;
        if self.transfer.take().is_some() {
            complete(accepted, write)?;
        }
        Ok(())
    }

    pub(crate) fn handle(
        &mut self,
        frame: &[u8],
        can_accept: bool,
        write: &mut impl Write,
    ) -> io::Result<Outcome> {
        let Ok(frame) = std::str::from_utf8(frame) else {
            self.finish(false, write)?;
            return Ok(Outcome::Error("Invalid image drop data".into()));
        };
        let (header, payload) = frame.split_once(';').unwrap_or((frame, ""));
        let more = field(header, "m") == Some("1");
        if payload.len() > 4096 {
            self.finish(false, write)?;
            return Ok(Outcome::Error(
                "Image drop exceeded the terminal packet limit".into(),
            ));
        }
        if field(header, "t") == Some("R") {
            *self = Self::default();
            return Ok(Outcome::Error(
                "The terminal could not read the dropped image".into(),
            ));
        }
        if self.partial_offer.is_some() || matches!(field(header, "t"), Some("m" | "M")) {
            let (header, mut types) = self
                .partial_offer
                .take()
                .unwrap_or_else(|| (header.to_owned(), String::new()));
            if types.len() + payload.len() > MAX_LIST_BYTES {
                self.finish(false, write)?;
                return Ok(Outcome::Error("Too many image drop formats".into()));
            }
            types.push_str(payload);
            if more {
                self.partial_offer = Some((header, types));
                return Ok(Outcome::Pending);
            }
            return self.offer(&header, &types, can_accept, write);
        }
        let Some(transfer) = &mut self.transfer else {
            return Ok(Outcome::Pending);
        };
        match transfer.receive(header, payload, more) {
            Ok(result) => Ok(result),
            Err(err) => {
                self.finish(false, write)?;
                Ok(Outcome::Error(format!(
                    "Cannot attach dropped image: {err}"
                )))
            }
        }
    }

    fn offer(
        &mut self,
        header: &str,
        types: &str,
        can_accept: bool,
        write: &mut impl Write,
    ) -> io::Result<Outcome> {
        let released = field(header, "t") == Some("M");
        if self.transfer.is_some() {
            self.finish(false, write)?;
        }
        // Moves can omit the list. The release always supplies the final order.
        if released || !types.is_empty() || cell(header).is_none() {
            self.offered = [
                FILES,
                "image/png",
                "image/jpeg",
                "image/heic",
                "image/heif",
                "image/heiv",
            ]
            .into_iter()
            .find_map(|mime| {
                types
                    .split_ascii_whitespace()
                    .position(|t| t == mime)
                    .map(|index| (index + 1, mime))
            });
        }
        let copy =
            can_accept && cell(header).is_some() && matches!(field(header, "o"), Some("1" | "3"));
        let selected = self.offered.filter(|_| copy);
        if !released {
            if let Some((_, mime)) = selected {
                write!(write, "\x1b]72;t=m:o=1;{mime}\x1b\\")?;
            } else {
                write.write_all(b"\x1b]72;t=m:o=0\x1b\\")?;
            }
            write.flush()?;
            return Ok(Outcome::Pending);
        }
        self.offered = None;
        let Some((index, mime)) = selected else {
            complete(false, write)?;
            return Ok(Outcome::Cancelled);
        };
        let file = match tempfile::tempfile() {
            Ok(file) => file,
            Err(err) => {
                complete(false, write)?;
                return Ok(Outcome::Error(format!("Cannot store dropped image: {err}")));
            }
        };
        self.transfer = Some(Transfer {
            index,
            mime,
            file,
            remaining: if mime == FILES {
                MAX_LIST_BYTES as u64
            } else {
                MAX_PASTED_IMAGE_BYTES
            },
            encoded: Vec::new(),
            more: false,
        });
        write!(write, "\x1b]72;t=r:x={index}\x1b\\")?;
        write.flush()?;
        Ok(Outcome::Started)
    }
}

fn complete(accepted: bool, write: &mut impl Write) -> io::Result<()> {
    write!(write, "\x1b]72;t=r:o={}\x1b\\", u8::from(accepted))?;
    write.flush()
}

struct Transfer {
    index: usize,
    mime: &'static str,
    file: File,
    remaining: u64,
    encoded: Vec<u8>,
    more: bool,
}

impl Transfer {
    fn receive(&mut self, header: &str, payload: &str, more: bool) -> anyhow::Result<Outcome> {
        if !self.more {
            ensure!(
                field(header, "t") == Some("r")
                    && field(header, "x").and_then(|n| n.parse().ok()) == Some(self.index),
                "unexpected drop response"
            );
            ensure!(
                field(header, "X") != Some("1"),
                "remote file drops are unsupported"
            );
        }
        // Only an empty final packet ends the transfer. Each data response can
        // span several packets, with metadata only on its first packet.
        self.more = more;
        self.append(payload)?;
        if !payload.is_empty() || more {
            return Ok(Outcome::Pending);
        }
        self.file.rewind()?;
        if self.mime == FILES {
            let mut list = String::new();
            self.file.read_to_string(&mut list)?;
            return stage_files(&list).map(Outcome::Images);
        }
        if matches!(self.mime, "image/heic" | "image/heif" | "image/heiv") {
            return Ok(Outcome::Images(vec![stage_heif(&mut self.file)?]));
        }
        let format = ImageFormat::from_mime_type(self.mime).context("unsupported image format")?;
        let reader = ImageReader::with_format(BufReader::new(&self.file), format);
        Ok(Outcome::Images(vec![stage(reader)?]))
    }

    fn append(&mut self, payload: &str) -> anyhow::Result<()> {
        // Decode complete base64 groups now and keep up to three bytes for the next packet.
        self.encoded.extend_from_slice(payload.as_bytes());
        let len = if self.more {
            self.encoded.len() / 4 * 4
        } else {
            self.encoded.len()
        };
        let engine = if self.encoded[..len].ends_with(b"=") {
            STANDARD
        } else {
            STANDARD_NO_PAD
        };
        let decoded = engine.decode(&self.encoded[..len])?;
        self.encoded.drain(..len);
        self.remaining = self
            .remaining
            .checked_sub(decoded.len() as u64)
            .context("drop exceeds the input size limit")?;
        self.file.write_all(&decoded)?;
        Ok(())
    }
}

fn stage_files(list: &str) -> anyhow::Result<Vec<TempPath>> {
    let mut images = Vec::new();
    let mut remaining = MAX_PASTED_IMAGE_BYTES;
    for line in list
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
    {
        let url = Url::parse(line)?;
        ensure!(
            url.scheme() == "file" && url.host().is_none(),
            "expected a local file URL"
        );
        let path = url
            .to_file_path()
            .map_err(|()| anyhow::anyhow!("expected a local file URL"))?;
        ensure!(path.is_file(), "expected a regular image file");
        let mut file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "expected a regular image file");
        ensure!(
            meta.len() <= remaining,
            "images exceed the 1 GiB input limit"
        );
        let image = if heif::has_extension(&path) {
            stage_heif(&mut file)?
        } else {
            let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
            stage(reader)?
        };
        remaining = remaining
            .checked_sub(meta.len().max(image.metadata()?.len()))
            .context("images exceed the 1 GiB input limit")?;
        images.push(image);
    }
    ensure!(!images.is_empty(), "the drop did not contain an image");
    Ok(images)
}

fn stage_heif(file: &mut File) -> io::Result<TempPath> {
    heif::check_file(file)?;
    PastedImages::stage(file, ".heic", Ok)
}

fn stage(reader: ImageReader<impl io::BufRead + Seek>) -> anyhow::Result<TempPath> {
    let image = decode_oriented(reader, image::Limits::default())?;
    let mut copy = None;
    stage_images([image], |path| {
        copy = Some(path);
        Ok(())
    })?;
    copy.context("could not copy the dropped image")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn ag_drop_copies_local_files_before_acknowledging_the_release() -> anyhow::Result<()> {
        let mut session = DropSession::default();
        let mut out = Vec::new();
        session.handle(b"t=m:x=10:y=3:o=3;image/png text/uri-list", false, &mut out)?;
        session.handle(b"t=m:x=25:y=4:o=3", true, &mut out)?;
        assert_eq!(
            out,
            b"\x1b]72;t=m:o=0\x1b\\\x1b]72;t=m:o=1;text/uri-list\x1b\\"
        );
        out.clear();

        let dir = tempfile::tempdir()?;
        let image = dir.path().join("drop image.jpg");
        image::RgbImage::new(3, 2).save(&image)?;
        let url = Url::from_file_path(&image).unwrap();
        let encoded = STANDARD_NO_PAD.encode(format!("# Files\r\n{url}\r\n"));

        session.handle(
            b"t=M:x=35:y=4:o=1:m=1;text/plain image/png text/uri",
            true,
            &mut out,
        )?;
        let last = b"m=0;-list";
        assert_eq!(session.position(last), Some(Position::new(35, 4)));
        assert!(matches!(
            session.handle(last, true, &mut out)?,
            Outcome::Started
        ));
        assert_eq!(out, b"\x1b]72;t=r:x=3\x1b\\");
        out.clear();
        let first = format!("t=r:x=3:m=1;{}", &encoded[..7]);
        let second = format!("m=0;{}", &encoded[7..]);
        session.handle(first.as_bytes(), false, &mut out)?;
        session.handle(second.as_bytes(), false, &mut out)?;
        let Outcome::Images(files) = session.handle(b"t=r:x=3", false, &mut out)? else {
            anyhow::bail!("expected a copy of the dropped image");
        };
        assert!(out.is_empty());
        session.finish(true, &mut out)?;
        assert_eq!(out, b"\x1b]72;t=r:o=1\x1b\\");
        dir.close()?;
        assert_eq!(files.len(), 1);
        assert_eq!(image::image_dimensions(&files[0])?, (3, 2));
        Ok(())
    }

    #[test]
    fn ag_drop_cancels_invalid_releases_and_ignores_late_data() -> io::Result<()> {
        let mut session = DropSession::default();
        let mut out = Vec::new();
        let release = b"t=M:x=10:y=4:o=1;image/png";
        assert!(matches!(
            session.handle(release, false, &mut out)?,
            Outcome::Cancelled
        ));
        assert_eq!(out, b"\x1b]72;t=r:o=0\x1b\\");
        out.clear();
        session.handle(release, true, &mut out)?;
        session.handle(b"t=r:x=1;mQ==", false, &mut out)?;
        session.finish(false, &mut out)?;
        assert!(matches!(
            session.handle(b"t=r:x=1", false, &mut out)?,
            Outcome::Pending
        ));
        assert_eq!(out, b"\x1b]72;t=r:x=1\x1b\\\x1b]72;t=r:o=0\x1b\\");
        Ok(())
    }

    #[test]
    fn ag_drop_rejects_remote_urls_and_corrupt_images() -> io::Result<()> {
        for (mime, bytes) in [
            ("text/uri-list", "file://example.org/image.png"),
            ("text/uri-list", "https://example.org/image.png"),
            ("image/jpeg", "not a JPEG"),
        ] {
            let mut session = DropSession::default();
            let mut out = Vec::new();
            let release = format!("t=M:x=10:y=4:o=1;{mime}");
            let data = format!("t=r:x=1;{}", STANDARD.encode(bytes));
            session.handle(release.as_bytes(), true, &mut out)?;
            session.handle(data.as_bytes(), false, &mut out)?;
            assert!(matches!(
                session.handle(b"t=r:x=1", false, &mut out)?,
                Outcome::Error(_)
            ));
            assert_eq!(out, b"\x1b]72;t=r:x=1\x1b\\\x1b]72;t=r:o=0\x1b\\");
        }
        Ok(())
    }
}
