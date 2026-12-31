//! [ag] Parse OSC 72 image drops and acknowledge the transfer after the caller owns its copies.

use anyhow::Context;
use anyhow::ensure;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use std::io;
use std::path::PathBuf;
use url::Url;

pub mod framing;

#[cfg(test)]
mod tests;

pub const ENABLE: &[u8] =
    b"\x1b]72;t=a;text/uri-list image/png image/jpeg image/heic image/heif image/heiv\x1b\\";
pub const DISABLE: &[u8] = b"\x1b]72;t=A\x1b\\";
const MAX_LIST_BYTES: usize = 1024 * 1024;
const FILES: &str = "text/uri-list";

const MAX_PACKET_BYTES: usize = 4096;

#[derive(Debug)]
pub enum Outcome<Images> {
    Pending,
    Started,
    Cancelled,
    Images(Images),
    Error(String),
}

pub enum Content {
    Files,
    Heif,
    Image(&'static str),
}

pub trait Storage: Sized {
    type Images;
    const MAX_BYTES: u64;

    fn create() -> io::Result<Self>;
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn stage(&mut self, content: Content) -> anyhow::Result<Self::Images>;
}

pub struct Session<S> {
    offered: Option<(usize, &'static str)>,
    partial_offer: Option<(String, String)>,
    transfer: Option<Transfer<S>>,
}

impl<S> Default for Session<S> {
    fn default() -> Self {
        Self {
            offered: None,
            partial_offer: None,
            transfer: None,
        }
    }
}

fn field<'a>(header: &'a str, key: &str) -> Option<&'a str> {
    header
        .split(':')
        .filter_map(|s| s.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn cell(header: &str) -> Option<(u16, u16)> {
    if !matches!(field(header, "t"), Some("m" | "M")) {
        return None;
    }
    Some((
        field(header, "x")?.parse().ok()?,
        field(header, "y")?.parse().ok()?,
    ))
}

impl<S: Storage> Session<S> {
    pub fn position(&self, frame: &[u8]) -> Option<(u16, u16)> {
        if let Some((header, _)) = &self.partial_offer {
            return cell(header);
        }
        cell(std::str::from_utf8(frame).ok()?.split(';').next()?)
    }

    pub fn finish(
        &mut self,
        accepted: bool,
        write: &mut impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        self.partial_offer = None;
        self.offered = None;
        if self.transfer.take().is_some() {
            complete(accepted, write)?;
        }
        Ok(())
    }

    pub fn handle(
        &mut self,
        frame: &[u8],
        can_accept: bool,
        write: &mut impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<Outcome<S::Images>> {
        let Ok(frame) = std::str::from_utf8(frame) else {
            self.finish(false, write)?;
            return Ok(Outcome::Error("Invalid image drop data".into()));
        };
        let (header, payload) = frame.split_once(';').unwrap_or((frame, ""));
        let more = field(header, "m") == Some("1");
        if payload.len() > MAX_PACKET_BYTES {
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
        write: &mut impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<Outcome<S::Images>> {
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
                write(format!("\x1b]72;t=m:o=1;{mime}\x1b\\").as_bytes())?;
            } else {
                write(b"\x1b]72;t=m:o=0\x1b\\")?;
            }
            return Ok(Outcome::Pending);
        }
        self.offered = None;
        let Some((index, mime)) = selected else {
            complete(false, write)?;
            return Ok(Outcome::Cancelled);
        };

        let storage = match S::create() {
            Ok(storage) => storage,
            Err(err) => {
                complete(false, write)?;
                return Ok(Outcome::Error(format!("Cannot store dropped image: {err}")));
            }
        };
        self.transfer = Some(Transfer {
            index,
            mime,
            storage,
            remaining: if mime == FILES {
                MAX_LIST_BYTES as u64
            } else {
                S::MAX_BYTES
            },
            encoded: Vec::new(),
            more: false,
        });

        write(format!("\x1b]72;t=r:x={index}\x1b\\").as_bytes())?;
        Ok(Outcome::Started)
    }
}

fn complete(accepted: bool, write: &mut impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    write(format!("\x1b]72;t=r:o={}\x1b\\", u8::from(accepted)).as_bytes())
}

struct Transfer<S> {
    index: usize,
    mime: &'static str,
    storage: S,
    remaining: u64,
    encoded: Vec<u8>,
    more: bool,
}

impl<S: Storage> Transfer<S> {
    fn receive(
        &mut self,
        header: &str,
        payload: &str,
        more: bool,
    ) -> anyhow::Result<Outcome<S::Images>> {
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

        let content = match self.mime {
            FILES => Content::Files,
            "image/heic" | "image/heif" | "image/heiv" => Content::Heif,
            mime => Content::Image(mime),
        };
        self.storage.stage(content).map(Outcome::Images)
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
        self.storage.append(&decoded)?;
        Ok(())
    }
}

pub fn local_files(list: &str) -> impl Iterator<Item = anyhow::Result<PathBuf>> + '_ {
    list.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let url = Url::parse(line)?;
            ensure!(
                url.scheme() == "file" && url.host().is_none(),
                "expected a local file URL"
            );
            url.to_file_path()
                .map_err(|()| anyhow::anyhow!("expected a local file URL"))
        })
}

/// The larger of the original file and its staged copy counts against the input limit.
pub struct FileBudget {
    remaining: u64,
}

impl FileBudget {
    pub fn new(limit: u64) -> Self {
        Self { remaining: limit }
    }

    pub fn check(&self, original: u64) -> anyhow::Result<()> {
        ensure!(
            original <= self.remaining,
            "images exceed the 1 GiB input limit"
        );
        Ok(())
    }

    pub fn record(&mut self, original: u64, staged: u64) -> anyhow::Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(original.max(staged))
            .context("images exceed the 1 GiB input limit")?;
        Ok(())
    }
}
