//! [ag] A reaction updates a sent prompt without changing its text or copy ranges.

use super::UserHistoryCell;
use crate::history_cell::HistoryCell;
use crate::style::history_prompt_style;
use codex_app_server_protocol::FunctionCallOutputKind;
use codex_app_server_protocol::ThreadItemPayload;
use codex_protocol::models::FunctionCallOutputBody;
use codex_protocol::reaction;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Reaction {
    pub(crate) client_id: String,
    pub(crate) emoji: &'static str,
}

impl Reaction {
    pub(crate) fn from_item(item: &ThreadItemPayload) -> Option<Self> {
        let ThreadItemPayload::FunctionCallOutput {
            id,
            name,
            namespace: Some(namespace),
            kind: Some(FunctionCallOutputKind::ToolResult),
            output: FunctionCallOutputBody::Text(text),
            ..
        } = item
        else {
            return None;
        };
        if !id.starts_with(reaction::ITEM_PREFIX)
            || namespace != reaction::NAMESPACE
            || name != reaction::TOOL_NAME
        {
            return None;
        }
        let result: reaction::Reaction = serde_json::from_str(text).ok()?;
        if result.client_id.is_empty() {
            return None;
        }
        Some(Self {
            client_id: result.client_id,
            emoji: emojis::get(&result.emoji)?.as_str(),
        })
    }

    pub(crate) fn target<'a>(
        &self,
        cells: &'a [Arc<dyn HistoryCell>],
    ) -> Option<(usize, &'a UserHistoryCell)> {
        cells.iter().enumerate().rev().find_map(|(index, cell)| {
            let prompt = cell.as_any().downcast_ref::<UserHistoryCell>()?;
            (prompt.cloud_prompt_id() == Some(self.client_id.as_str())).then_some((index, prompt))
        })
    }
}

impl UserHistoryCell {
    pub(crate) fn with_reaction(&self, emoji: &'static str) -> Option<Arc<dyn HistoryCell>> {
        if self.presentation.reaction.is_some() {
            return None;
        }
        let mut prompt = self.clone();
        prompt.presentation.reaction = Some(emoji);
        Some(Arc::new(prompt))
    }

    pub(super) fn reaction_edge(&self, width: u16) -> Option<Line<'static>> {
        let emoji = self.presentation.reaction?;
        let prompt = history_prompt_style();
        let glyph = Span::styled(emoji, prompt);
        // Reserve two corners and one column between the badge and the right edge.
        let left = usize::from(width).checked_sub(glyph.width() + 3)?;
        let (before, after, edge) = match prompt.bg {
            None | Some(Color::Reset) => (" ".repeat(left + 1), "  ", Style::reset()),
            // Both corners fill the upper half and extend toward the emoji below it.
            Some(fill) => (
                format!("{}▜", "▀".repeat(left)),
                "▛▀",
                Style::reset().fg(fill),
            ),
        };
        Some(Line::from(vec![
            Span::styled(before, edge),
            glyph,
            Span::styled(after, edge),
        ]))
    }
}

/// The bottom edge includes the right margin that the text layout reserves.
pub(crate) fn render_edge(cell: &dyn HistoryCell, area: Rect, buf: &mut Buffer) {
    if let Some(prompt) = cell.as_any().downcast_ref::<UserHistoryCell>()
        && let Some(edge) = prompt.reaction_edge(area.width)
    {
        buf.set_line(area.x, area.y, &edge, area.width);
    }
}
