//! [ag] Preserve legacy provider lists when a user edits individual keys.

use super::ConfigDocument;
use super::TraversalMode;
use codex_provider_config::edit;
use codex_provider_config::edit::Layout;
use codex_provider_config::edit::Row;
use toml_edit::ArrayOfTables;
use toml_edit::Item;
use toml_edit::Table;
use toml_edit::value;

pub(super) fn field_value(segments: &[String], item: Item) -> Option<Item> {
    if edit::edits_models(segments) && item.as_array().is_some_and(|rows| !rows.is_empty()) {
        Some(Item::ArrayOfTables(item.into_array_of_tables().ok()?))
    } else {
        Some(item)
    }
}

impl ConfigDocument {
    pub(super) fn legacy_provider_id<'a>(&mut self, segments: &'a [String]) -> Option<&'a str> {
        let id = edit::provider_id(segments)?;
        let root = self.doc.as_table_mut();
        let entries = root.get("model_providers")?;
        match edit::layout(
            entries.as_array().map(toml_edit::Array::len),
            entries.is_array_of_tables(),
        ) {
            Layout::LegacyList => Some(id),
            Layout::Keyed => None,
            Layout::RemoveEmptyArray => {
                root.remove("model_providers");
                None
            }
        }
    }

    fn provider_rows(&mut self) -> Option<&mut ArrayOfTables> {
        let entries = self.doc.as_table_mut().get_mut("model_providers")?;
        if entries.is_array() {
            *entries = Item::ArrayOfTables(entries.clone().into_array_of_tables().ok()?);
        }
        entries.as_array_of_tables_mut()
    }

    fn provider_position(
        &mut self,
        id: &str,
        mode: TraversalMode,
    ) -> Option<(&mut ArrayOfTables, usize)> {
        let rows = self.provider_rows()?;
        let position = edit::row(
            id,
            rows.iter().map(|row| row.get("id").and_then(Item::as_str)),
            matches!(mode, TraversalMode::Create),
        )?;
        let index = match position {
            Row::Existing(index) => index,
            Row::Append => {
                let mut row = Table::new();
                row.insert("id", value(id.to_owned()));
                rows.push(row);
                rows.len() - 1
            }
        };
        Some((rows, index))
    }

    pub(super) fn replace_provider(&mut self, id: &str, item: Item) -> bool {
        let Ok(mut replacement) = item.into_table() else {
            return false;
        };
        let Some((rows, index)) = self.provider_position(id, TraversalMode::Create) else {
            return false;
        };
        replacement.insert("id", value(id.to_owned()));
        let Some(row) = rows.get_mut(index) else {
            return false;
        };
        *row = replacement;
        true
    }

    pub(super) fn remove_provider(&mut self, id: &str) -> bool {
        let Some((rows, index)) = self.provider_position(id, TraversalMode::Existing) else {
            return false;
        };
        rows.remove(index);
        true
    }

    pub(super) fn provider_root(
        &mut self,
        segments: &[String],
        mode: TraversalMode,
    ) -> Option<(&mut Table, usize)> {
        let Some(id) = self.legacy_provider_id(segments) else {
            return Some((self.doc.as_table_mut(), 0));
        };
        let (rows, index) = self.provider_position(id, mode)?;
        Some((rows.get_mut(index)?, 2))
    }
}
