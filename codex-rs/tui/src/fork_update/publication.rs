// [ag] Read publication times for each release and format local timestamps.
use anyhow::Context;
use anyhow::Result;
use chrono::DateTime;
use chrono::Local;
use chrono::Utc;
use regex_lite::Regex;
#[cfg(unix)]
use std::mem::MaybeUninit;

pub(super) fn published_at(html: &[u8]) -> Result<DateTime<Utc>> {
    // GitHub labels the publication time separately from other dates on the release page.
    let publication = Regex::new(r#"released this\s*<relative-time\b[^>]*\sdatetime="([^"]+)""#)?;
    let (_, [timestamp]) = publication
        .captures(std::str::from_utf8(html)?)
        .context("GitHub did not report the release publication time")?
        .extract();
    timestamp.parse().context("Invalid GitHub publication time")
}

pub(super) fn fork_published_at(
    tag: &str,
    fetch: impl FnOnce(&str) -> Result<Vec<u8>>,
) -> Result<DateTime<Utc>> {
    let escaped = tag.replace('+', "%2B");
    let url = format!("{}/tag/{escaped}", super::RELEASES);
    published_at(&fetch(&url)?)
}

pub(super) fn local_time(timestamp: DateTime<Utc>) -> String {
    let local = timestamp.with_timezone(&Local);
    let zone = abbreviation(timestamp).unwrap_or_else(|| format!("UTC{}", local.offset()));
    format!("{} {zone}", local.format("%b %-d, %Y at %-I:%M %p"))
}

#[cfg(unix)]
fn abbreviation(timestamp: DateTime<Utc>) -> Option<String> {
    let seconds = timestamp.timestamp();
    #[cfg(target_pointer_width = "32")]
    let seconds = libc::time_t::try_from(seconds).ok()?;
    let mut local = MaybeUninit::uninit();
    let mut zone = [0_u8; 64];
    // SAFETY: localtime_r initializes local on success. strftime writes at most zone.len() bytes.
    let len = unsafe {
        let time = libc::localtime_r(&seconds, local.as_mut_ptr());
        if time.is_null() {
            return None;
        }
        libc::strftime(zone.as_mut_ptr().cast(), zone.len(), c"%Z".as_ptr(), time)
    };
    if len == 0 {
        return None;
    }
    Some(std::str::from_utf8(&zone[..len]).ok()?.to_owned())
}

#[cfg(not(unix))]
fn abbreviation(_timestamp: DateTime<Utc>) -> Option<String> {
    None
}
