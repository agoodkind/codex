use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use std::ops::Range;

pub fn command_label(server: &str, name: &str) -> String {
    let segment = |name: &str| {
        name.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                    ch
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    format!("{}:{}", segment(server), segment(name))
}

// Preserve the exact target across history recall, even when two entries share a display name.
pub fn binding(server: &str, name: &str, skill_uri: Option<&str>) -> String {
    let encode = |value: &str| URL_SAFE_NO_PAD.encode(value);
    format!(
        "mcp-command://{}/{}/{}",
        encode(server),
        encode(name),
        skill_uri.map(encode).unwrap_or_default()
    )
}

pub fn mentions(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.match_indices('$').filter_map(move |(index, _)| {
        if index != 0
            && text[..index].ends_with(|ch: char| ch.is_alphanumeric() || ch == '_' || ch == '\\')
        {
            return None;
        }
        let rest = &text[index + 1..];
        let end = rest
            .find(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | '-' | ':'))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        name.contains(':').then_some((name, &rest[end..]))
    })
}

pub fn is_binding(path: &str) -> bool {
    path.starts_with("mcp-command://")
}

/// A completed command stays bound when the next byte terminates the mention.
pub fn completed_command<'a>(
    prefix: char,
    token: &str,
    range: &Range<usize>,
    mut elements: impl Iterator<Item = &'a Range<usize>>,
    terminates: impl Fn(usize) -> bool,
) -> bool {
    prefix == '$'
        && token.contains(':')
        && elements.any(|element| {
            element.start == range.start && element.end <= range.end && terminates(element.end)
        })
}
