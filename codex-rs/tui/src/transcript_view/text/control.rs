use super::DisclosureAnchor;
use crate::line_truncation::truncate_line_to_width;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::project_hyperlink_columns;
use ratatui::style::Stylize;

pub(super) fn display_line(
    label: &HyperlinkLine,
    anchor: DisclosureAnchor,
    indent: usize,
    width: u16,
) -> HyperlinkLine {
    let mut line = label.line.clone();
    line.spans.insert(0, " ".repeat(indent).into());
    let line = if anchor == DisclosureAnchor::Block {
        line.red()
    } else {
        line.dim()
    };
    let mut displayed = HyperlinkLine::new(truncate_line_to_width(line, usize::from(width)));
    let visible = displayed.width().saturating_sub(indent);
    displayed.hyperlinks = project_hyperlink_columns(&label.hyperlinks, 0..visible, indent);
    displayed
}
