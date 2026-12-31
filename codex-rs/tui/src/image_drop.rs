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
use codex_terminal_drop::Content;
pub(crate) use codex_terminal_drop::DISABLE;
pub(crate) use codex_terminal_drop::ENABLE;
use codex_terminal_drop::FileBudget;
use codex_terminal_drop::Session;
use codex_terminal_drop::Storage;
use codex_terminal_drop::local_files;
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

pub(crate) type Outcome = codex_terminal_drop::Outcome<Vec<TempPath>>;

#[derive(Default)]
pub(crate) struct DropSession(Session<FileBuffer>);

fn reply(write: &mut impl Write) -> impl FnMut(&[u8]) -> io::Result<()> {
    move |bytes| {
        write.write_all(bytes)?;
        write.flush()
    }
}

impl DropSession {
    pub(crate) fn position(&self, frame: &[u8]) -> Option<Position> {
        self.0.position(frame).map(|(x, y)| Position::new(x, y))
    }

    pub(crate) fn finish(&mut self, accepted: bool, write: &mut impl Write) -> io::Result<()> {
        self.0.finish(accepted, &mut reply(write))
    }

    pub(crate) fn handle(
        &mut self,
        frame: &[u8],
        can_accept: bool,
        write: &mut impl Write,
    ) -> io::Result<Outcome> {
        self.0.handle(frame, can_accept, &mut reply(write))
    }
}

struct FileBuffer(File);

impl Storage for FileBuffer {
    type Images = Vec<TempPath>;
    const MAX_BYTES: u64 = MAX_PASTED_IMAGE_BYTES;

    fn create() -> io::Result<Self> {
        tempfile::tempfile().map(Self)
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }

    fn stage(&mut self, content: Content) -> anyhow::Result<Self::Images> {
        self.0.rewind()?;
        match content {
            Content::Files => {
                let mut list = String::new();
                self.0.read_to_string(&mut list)?;
                stage_files(&list)
            }
            Content::Heif => Ok(vec![stage_heif(&mut self.0)?]),
            Content::Image(mime) => {
                let format =
                    ImageFormat::from_mime_type(mime).context("unsupported image format")?;
                let reader = ImageReader::with_format(BufReader::new(&self.0), format);
                Ok(vec![stage(reader)?])
            }
        }
    }
}

fn stage_files(list: &str) -> anyhow::Result<Vec<TempPath>> {
    let mut images = Vec::new();
    let mut budget = FileBudget::new(MAX_PASTED_IMAGE_BYTES);
    for path in local_files(list) {
        let path = path?;
        ensure!(path.is_file(), "expected a regular image file");
        let mut file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "expected a regular image file");
        budget.check(meta.len())?;
        let image = if heif::has_extension(&path) {
            stage_heif(&mut file)?
        } else {
            let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
            stage(reader)?
        };
        budget.record(meta.len(), image.metadata()?.len())?;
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
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use base64::engine::general_purpose::STANDARD_NO_PAD;
    use pretty_assertions::assert_eq;
    use url::Url;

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
