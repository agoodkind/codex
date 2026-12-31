//! [ag] Parse colon-prefixed emoji names and rank matching shortcodes, labels and aliases.

use codex_utils_fuzzy_match::fuzzy_match;
use emojis::Emoji;
use std::ops::Range;

#[cfg(test)]
mod tests;

/// The caller supplies the text before the cursor and identifies protected draft elements.
pub fn token(
    prefix: &str,
    overlaps_element: impl FnOnce(Range<usize>) -> bool,
) -> Option<(Range<usize>, &str)> {
    let word = prefix.rsplit(char::is_whitespace).next()?;
    let query = word.strip_prefix(':')?;
    let range = prefix.len() - word.len()..prefix.len();
    if !query
        .bytes()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'+' | b'-'))
        || overlaps_element(range.clone())
    {
        return None;
    }
    Some((range, query))
}

/// Each common choice supplies a glyph, a label and space-separated aliases.
pub fn search(query: &str, choices: &[(&str, &str, &str)]) -> Vec<&'static Emoji> {
    if query.is_empty() {
        return choices
            .iter()
            .filter_map(|(glyph, ..)| emojis::get(glyph))
            .collect();
    }
    let mut matches = Vec::new();
    for emoji in emojis::iter() {
        let variants = emoji.skin_tones().into_iter().flatten().skip(1);
        for entry in std::iter::once(emoji).chain(variants) {
            let common = choices.iter().find(|(glyph, ..)| *glyph == entry.as_str());
            let aliases = common.into_iter().flat_map(|(_, label, aliases)| {
                std::iter::once(*label).chain(aliases.split_whitespace())
            });
            let terms = entry
                .shortcodes()
                .chain(std::iter::once(entry.name()))
                .chain(aliases);
            let best = terms
                .filter(|term| term.len() >= query.len())
                .filter_map(|term| {
                    fuzzy_match(term, query)
                        .map(|(_, score)| (!term.eq_ignore_ascii_case(query), score))
                })
                .min();
            if let Some(score) = best {
                matches.push((score, common.is_none(), entry));
            }
        }
    }
    matches.sort_by_key(|&(score, uncommon, _)| (score, uncommon));
    matches.into_iter().map(|(_, _, entry)| entry).collect()
}
