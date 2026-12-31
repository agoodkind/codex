use super::MentionType;
use super::SearchResult;
use crate::resume_picker::format_relative_time;
use chrono::DateTime;
use chrono::Utc;
use ratatui::style::Stylize;
use ratatui::text::Span;

pub(super) fn updated_column(
    row: &SearchResult,
    reference: DateTime<Utc>,
    width: usize,
) -> Span<'static> {
    // Keep room for the chat title and type in very narrow terminals.
    if row.mention_type != MentionType::Task || width < 24 {
        return Span::default();
    }
    let updated = format_relative_time(reference, row.updated_at);
    format!("{updated:>8}  ").dim()
}

#[cfg(test)]
mod tests;
