//! [ag] Render tool headings with the terminal's link destinations.
use super::ToolGroup;
use super::command_results::Kind;
use super::command_results::Part;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_transcript_format::tools::Header;
use codex_transcript_format::tools::HeaderLine;
pub(super) use codex_transcript_format::tools::Summary;
use ratatui::style::Stylize;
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
        if arrow == "▾"
            && self.call_count > 1
            && let Some(line) = self.brief.as_ref().and_then(|b| b.expanded())
        {
            return line;
        }
        self.render_header(arrow, false)
    }

    pub(super) fn short_push_header(&self, arrow: &str) -> Option<Box<HyperlinkLine>> {
        self.heading()
            .has_short_header(arrow)
            .then(|| Box::new(self.render_header(arrow, true)))
            .or_else(|| self.short_reviews(arrow))
    }

    // [ag] Keep review links clickable when the full result would wrap.
    fn short_reviews(&self, arrow: &str) -> Option<Box<HyperlinkLine>> {
        let mut results = self.summary.outcomes.iter().rev().flatten();
        let first = results.next()?;
        let verb = match first.kind {
            Kind::NewReview if first.verb == "created" => "Created",
            Kind::Review if first.verb.starts_with("updated ") => "Updated",
            _ => return None,
        };
        let mut line = HyperlinkLine::from(format!("{arrow} {verb}"));
        for op in std::iter::once(first).chain(results).take(2) {
            if op.kind != first.kind || op.verb != first.verb {
                return None;
            }
            let [Part::Text("PR "), Part::Link(label, url), ..] = op.parts.as_slice() else {
                return None;
            };
            line.push_span(" ".into(), None);
            line.push_span(Span::raw(label.clone()).bold().underlined(), Some(url));
        }
        Some(Box::new(line))
    }

    pub(super) fn result_line(&self, numbers_only: bool) -> HyperlinkLine {
        let mut line = HyperlinkLine::default();
        self.heading().write(&mut line, "▸", numbers_only);
        line
    }

    fn render_header(&self, arrow: &str, numbers_only: bool) -> HyperlinkLine {
        let mut line = HyperlinkLine::from(format!("{arrow} "));
        self.heading().write(&mut line, arrow, numbers_only);
        line
    }
}
