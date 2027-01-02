//! [ag] Indent expanded results without adding decoration to selectable text.

use super::Buffer;
use super::DisclosureAnchor;
use super::HyperlinkLine;
use super::LogicalLine;
use super::Rect;
use super::Style;
use super::TextLayout;
use super::TextRow;
use super::layout_line;
use super::logical_lines;

#[derive(Clone, Copy, Default)]
pub(in crate::transcript_view) enum Detail {
    #[default]
    Plain,
    Message,
    Result,
    Nested,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Block {
    pub(super) depth: Detail,
    pub(super) lines: usize,
}

impl Detail {
    fn inset(self, width: u16) -> u16 {
        let indent = crate::history_cell::activity_preview::disclosure_indent(width);
        let columns = match self {
            Self::Plain => 0,
            Self::Message => 2,
            Self::Result => indent + 2,
            Self::Nested => indent + 4,
        };
        columns.min(width.saturating_sub(1))
    }

    pub(super) fn bar_column(self, width: u16) -> usize {
        usize::from(self.inset(width).saturating_sub(2))
    }

    pub(in crate::transcript_view) fn body_width(self, width: u16) -> u16 {
        (width - self.inset(width)).max(1)
    }

    pub(in crate::transcript_view) fn layout(
        self,
        lines: Vec<HyperlinkLine>,
        auxiliary: Vec<HyperlinkLine>,
        width: u16,
    ) -> TextLayout {
        if matches!(self, Self::Plain) {
            let mut lines = lines;
            lines.extend(auxiliary);
            return TextLayout::new(lines, width);
        }
        let mut logical = logical_lines(&lines);
        let block = Block {
            depth: self,
            lines: logical.len(),
        };
        logical.extend(logical_lines(&auxiliary));
        TextLayout::from_logical(logical, width, block)
    }
}

impl Block {
    pub(super) fn wrap(
        self,
        index: usize,
        line: &LogicalLine,
        start: usize,
        width: u16,
    ) -> Vec<TextRow> {
        if index >= self.lines {
            return layout_line(line, start, width);
        }
        let inset = self.depth.inset(width);
        let mut rows = layout_line(line, start, width - inset);
        for row in &mut rows {
            row.detail_inset = inset;
            row.first_column += usize::from(inset);
            row.content_width += inset;
        }
        rows
    }
}

impl TextLayout {
    pub(in crate::transcript_view) fn inside_detail(&self, row: usize, column: u16) -> bool {
        let inset = match self.rows.get(row) {
            Some(row) => row.detail_inset,
            None if row < self.row_count() => self.detail.depth.inset(self.width),
            None => return false,
        };
        inset > 0 && column >= inset.saturating_sub(2) && column < self.width
    }

    pub(in crate::transcript_view) fn image_width(&self) -> u16 {
        self.detail.depth.body_width(self.width)
    }

    pub(super) fn image_indent(&self, columns: u16) -> u16 {
        let margin = if self.image_left_aligned {
            2
        } else {
            (self.image_width() - columns) / 2
        };
        self.detail.depth.inset(self.width) + margin
    }

    pub(super) fn draw_image_bar(&self, area: Rect, buf: &mut Buffer, start: usize) {
        if self.image.is_none() || area.width == 0 {
            return;
        }
        let inset = self.detail.depth.inset(area.width);
        let end = self
            .row_count()
            .saturating_sub(start)
            .min(usize::from(area.height));
        for y in self.rows.len().saturating_sub(start)..end {
            self.draw_bar(buf, area.x, area.y + y as u16, inset);
        }
    }

    pub(super) fn draw_bar(&self, buf: &mut Buffer, x: u16, y: u16, inset: u16) {
        if inset == 0 {
            return;
        }
        let mut style = Style::default().dim();
        if self
            .disclosure_control
            .as_ref()
            .is_some_and(|control| control.anchor == DisclosureAnchor::Block)
        {
            style = style.fg(ratatui::style::Color::Red);
        }
        buf[(x + inset.saturating_sub(2), y)]
            .set_symbol("│")
            .set_style(style);
    }
}
