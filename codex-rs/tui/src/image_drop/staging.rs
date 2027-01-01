use crate::clipboard_paste::MAX_PASTED_IMAGE_BYTES;
use crate::clipboard_paste::PastedImages;
use crate::clipboard_paste::stage_images;
use crate::image_decode::decode_oriented;
use crate::image_decode::heif;
use anyhow::Context;
use anyhow::ensure;
use codex_terminal_drop::Content;
use codex_terminal_drop::FileBudget;
use codex_terminal_drop::Storage;
use codex_terminal_drop::local_files;
use image::ImageFormat;
use image::ImageReader;
use std::fs::File;
use std::io;
use std::io::BufReader;
use std::io::Read;
use std::io::Seek;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use tempfile::TempPath;

pub(super) struct FileBuffer(File);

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
