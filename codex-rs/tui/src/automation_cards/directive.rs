use super::Card;
use super::Cards;
use serde_json::Value;

const PREFIX: &str = "\u{e200}genui\u{e202}";
const SUFFIX: char = '\u{e201}';

pub(crate) fn contains(source: &str) -> bool {
    source.contains(PREFIX)
}

pub(crate) fn pending(source: &str) -> bool {
    source.starts_with(PREFIX) || (!source.is_empty() && PREFIX.starts_with(source))
}

pub(super) fn resolve<'a>(cards: &'a Cards, line: &str) -> Option<Option<&'a Card>> {
    let json = line.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?;
    let payload = serde_json::from_str::<Value>(json).ok()?;
    let reference = match payload.get("type") {
        Some(kind) if kind == "display_automation" => &payload,
        None => payload.get("display_automation")?,
        _ => return None,
    };
    let card = reference["automation_id"]
        .as_str()
        .and_then(|id| cards.get(id));

    Some(card)
}
