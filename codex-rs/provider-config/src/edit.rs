//! [ag] Resolve edits by provider ID while preserving the format of an existing provider list.

pub fn provider_id(segments: &[String]) -> Option<&str> {
    match segments {
        [providers, id, ..] if providers == "model_providers" => Some(id),
        _ => None,
    }
}

pub fn edits_models(segments: &[String]) -> bool {
    matches!(segments, [providers, _, field] if providers == "model_providers" && field == "models")
}

#[derive(Debug, PartialEq, Eq)]
pub enum Layout {
    Keyed,
    RemoveEmptyArray,
    LegacyList,
}

pub fn layout(inline_len: Option<usize>, array_of_tables: bool) -> Layout {
    match inline_len {
        Some(0) => Layout::RemoveEmptyArray,
        Some(_) => Layout::LegacyList,
        None if array_of_tables => Layout::LegacyList,
        None => Layout::Keyed,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Row {
    Existing(usize),
    Append,
}

pub fn row<'a>(
    id: &str,
    mut ids: impl Iterator<Item = Option<&'a str>>,
    create: bool,
) -> Option<Row> {
    match ids.position(|candidate| candidate == Some(id)) {
        Some(index) => Some(Row::Existing(index)),
        None if create => Some(Row::Append),
        None => None,
    }
}
