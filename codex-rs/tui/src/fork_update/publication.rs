// [ag] Read publication times for each release and format local timestamps.
use anyhow::Context;
use anyhow::Result;
use chrono::DateTime;
use chrono::Local;
use chrono::Utc;
use regex_lite::Regex;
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
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
        published_at: DateTime<Utc>,
    }

    let escaped = tag.replace('+', "%2B");
    let url = format!("https://api.github.com/repos/agoodkind/codex/releases/tags/{escaped}");
    let release: Release = serde_json::from_slice(&fetch(&url)?)?;
    anyhow::ensure!(
        release.tag_name == tag,
        "GitHub returned a different fork release"
    );
    Ok(release.published_at)
}

pub(super) fn local_time(timestamp: DateTime<Utc>) -> String {
    let local = timestamp.with_timezone(&Local);
    let zone = abbreviation(timestamp).unwrap_or_else(|| format!("UTC{}", local.offset()));
    format!("{} {zone}", local.format("%b %-d, %Y at %-I:%M %p"))
}

fn abbreviation(timestamp: DateTime<Utc>) -> Option<String> {
    let seconds: libc::time_t = timestamp.timestamp().try_into().ok()?;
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
