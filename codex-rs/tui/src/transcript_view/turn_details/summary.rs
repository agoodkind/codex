//! [ag] Render tool headings with the terminal's link destinations.
use super::ToolGroup;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_transcript_format::tools::Header;
use codex_transcript_format::tools::HeaderLine;
pub(super) use codex_transcript_format::tools::Summary;
use ratatui::text::Span;

impl HeaderLine for HyperlinkLine {
    fn push_span(&mut self, span: Span<'static>, destination: Option<&str>) {
        HyperlinkLine::push_span(self, span, destination);
    }

    fn directory(&mut self, path: &str, label: String) {
        super::directories::append(self, path, label);
    }
}

impl ToolGroup {
    fn heading(&self) -> Header<'_> {
        Header {
            summary: &self.summary,
            last_call: self.last_call.as_deref(),
            call_count: self.call_count,
            declined: self.declined,
            explored: self.explored,
            ran: self.ran,
        }
    }

    pub(super) fn header(&self, arrow: &str) -> HyperlinkLine {
        self.render_header(arrow, false)
    }

    pub(super) fn short_push_header(&self, arrow: &str) -> Option<Box<HyperlinkLine>> {
        self.heading()
            .has_short_header(arrow)
            .then(|| Box::new(self.render_header(arrow, true)))
    }

    fn render_header(&self, arrow: &str, numbers_only: bool) -> HyperlinkLine {
        let mut line = HyperlinkLine::from(format!("{arrow} "));
        self.heading().write(&mut line, arrow, numbers_only);
        line
    }
}
