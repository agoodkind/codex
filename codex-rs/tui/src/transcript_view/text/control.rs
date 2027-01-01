use super::DisclosureAnchor;
use crate::line_truncation::truncate_line_to_width;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::project_hyperlink_columns;
use ratatui::style::Stylize;

pub(super) fn display_rows(
    label: &HyperlinkLine,
    anchor: DisclosureAnchor,
    indent: usize,
    width: u16,
) -> Vec<HyperlinkLine> {
    let available = usize::from(width).saturating_sub(indent);
    let collapsed = anchor == DisclosureAnchor::Outcome && !label.line.to_string().starts_with('▾');
    let fitted = if collapsed {
        crate::transcript_view::turn_details::directories::fit(label, available)
    } else {
        None
    };
    let label = fitted.as_ref().unwrap_or(label);
    if matches!(anchor, DisclosureAnchor::Outcome | DisclosureAnchor::Chat)
        && available > 2
        && label.width() > available
    {
        if collapsed {
            let short = compact_outcome(label, available);
            return vec![display_line(&short, anchor, indent, width)];
        }
        return crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines(
            std::slice::from_ref(label),
            crate::wrapping::RtOptions::new(available),
        )
        .iter()
        .map(|row| display_line(row, anchor, indent, width))
        .collect();
    }
    vec![display_line(label, anchor, indent, width)]
}

// [ag] Keep the disclosure on one row, including during a resize.
fn compact_outcome(label: &HyperlinkLine, width: usize) -> HyperlinkLine {
    let mut line = truncate_line_to_width(label.line.clone(), width - 1);
    let hyperlinks = project_hyperlink_columns(&label.hyperlinks, 0..line.width(), 0);
    line.spans.push("…".into());
    HyperlinkLine {
        line,
        hyperlinks,
        source: None,
    }
}

fn display_line(
    label: &HyperlinkLine,
    anchor: DisclosureAnchor,
    indent: usize,
    width: u16,
) -> HyperlinkLine {
    let mut line = label.line.clone();
    line.spans.insert(0, " ".repeat(indent).into());
    let line = if anchor == DisclosureAnchor::Block {
        line.red()
    } else if anchor == DisclosureAnchor::Chat || line.style.fg == Some(ratatui::style::Color::Red)
    {
        line
    } else {
        line.dim()
    };
    let mut displayed = HyperlinkLine::new(truncate_line_to_width(line, usize::from(width)));
    let visible = displayed.width().saturating_sub(indent);
    displayed.hyperlinks = project_hyperlink_columns(&label.hyperlinks, 0..visible, indent);
    displayed
}
