//! [ag] Show only provider summaries in chat. Raw content keeps its separate transcript policy.

use super::*;

#[derive(Clone, Debug, Default)]
pub(crate) struct InlineReasoning {
    summary: codex_transcript_format::Summary,
    pub(crate) position: Option<uuid::Uuid>,
    source_item_id: Option<String>,
}

impl InlineReasoning {
    pub(crate) fn timing(&mut self, start: Option<i64>, end: Option<i64>) {
        self.summary.timing(start, end);
    }

    pub(crate) fn replace(&mut self, cwd: &Path, summary: &[String]) {
        self.summary.replace(cwd, summary);
    }

    pub(crate) fn append(&mut self, cwd: &Path, text: &str) {
        self.summary.append(cwd, text);
    }

    pub(crate) fn section(&mut self) {
        self.summary.section();
    }

    pub(crate) fn live(&self) -> Option<&dyn HistoryCell> {
        (!self.summary.parts().is_empty()).then_some(self)
    }

    pub(crate) fn uncommitted(&self) -> Option<&dyn HistoryCell> {
        self.live().filter(|_| self.position.is_none())
    }

    pub(crate) fn reserve(&mut self, item_id: &str) -> bool {
        if self.position.is_some()
            || self.summary.parts().is_empty()
            || self.body().trim().is_empty()
        {
            return false;
        }
        self.position = Some(uuid::Uuid::new_v4());
        self.source_item_id = Some(item_id.to_owned());
        true
    }

    pub(crate) fn from_cell(cell: &dyn HistoryCell) -> Option<&Self> {
        cell.as_any().downcast_ref::<Self>().or_else(|| {
            cell.as_any()
                .downcast_ref::<ReasoningSummaryCell>()?
                .inline_reasoning()
        })
    }

    pub(crate) fn heading(summaries: &[&Self]) -> String {
        codex_transcript_format::Summary::heading(&mut summaries.iter().map(|s| &s.summary))
    }

    fn body(&self) -> String {
        split_reasoning_summary_parts(self.summary.parts()).1
    }

    pub(crate) fn body_lines(summaries: &[&Self], width: u16) -> Vec<HyperlinkLine> {
        let mut lines = Vec::new();
        for summary in summaries {
            let body = summary.body();
            if body.trim().is_empty() {
                continue;
            }
            if !lines.is_empty() {
                lines.push(HyperlinkLine::from(""));
            }
            lines.extend(ReasoningSummaryCell::render_body(
                body.trim(),
                summary.summary.cwd(),
                width,
                Style::default().dim(),
            ));
        }
        lines
    }

    pub(crate) fn display_group(summaries: &[&Self], width: u16) -> Vec<HyperlinkLine> {
        let body = Self::body_lines(summaries, width);
        if body.is_empty() {
            return Vec::new();
        }
        let mut lines = vec![HyperlinkLine::from(
            Line::from(Self::heading(summaries)).dim(),
        )];
        lines.extend(body);
        let indent =
            Line::from(" ".repeat(usize::from(activity_preview::disclosure_indent(width))));
        crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines(
            &lines,
            RtOptions::new(width as usize)
                .initial_indent(indent.clone())
                .subsequent_indent(indent),
        )
    }
}

impl HistoryCell for InlineReasoning {
    fn activity_ids(&self) -> Vec<String> {
        self.source_item_id
            .iter()
            .map(|id| format!("reasoning:{id}"))
            .collect()
    }

    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        Self::display_group(&[self], width)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        raw_lines_from_source(self.body().trim())
    }
}

impl ReasoningSummaryCell {
    pub(crate) fn inline_reasoning(&self) -> Option<&InlineReasoning> {
        self.inline.as_ref()
    }

    pub(super) fn reasoning_ids(&self) -> Vec<String> {
        self.inline
            .as_ref()
            .and(self.source_item_id())
            .map(|id| format!("reasoning:{id}"))
            .into_iter()
            .collect()
    }

    pub(crate) fn finish_inline(&mut self, mut inline: InlineReasoning) {
        if !inline.body().trim().is_empty() {
            inline.summary.finish();
            self.inline = Some(inline);
        }
    }
}
