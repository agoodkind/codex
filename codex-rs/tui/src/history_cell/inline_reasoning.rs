//! [ag] Show only provider summaries in chat. Raw content keeps its separate transcript policy.

use super::*;

#[derive(Debug, Default)]
pub(crate) struct InlineReasoning {
    parts: Vec<String>,
    cwd: PathBuf,
    started_at_ms: Option<i64>,
    completed_at_ms: Option<i64>,
    finished: bool,
}

impl InlineReasoning {
    pub(crate) fn timing(&mut self, start: Option<i64>, end: Option<i64>) {
        self.started_at_ms = start.filter(|ms| *ms > 0).or(self.started_at_ms);
        self.completed_at_ms = end.filter(|ms| *ms > 0);
    }

    pub(crate) fn replace(&mut self, cwd: &Path, summary: &[String]) {
        if summary.iter().any(|part| !part.is_empty()) {
            self.cwd = cwd.to_owned();
            self.parts = summary.to_vec();
        }
    }

    pub(crate) fn append(&mut self, cwd: &Path, text: &str) {
        if self.parts.is_empty() {
            self.cwd = cwd.to_owned();
            self.parts.push(String::new());
        }
        if let Some(last) = self.parts.last_mut() {
            last.push_str(text);
        }
    }

    pub(crate) fn section(&mut self) {
        if self.parts.last().is_some_and(|part| !part.is_empty()) {
            self.parts.push(String::new());
        }
    }

    pub(crate) fn live(&self) -> Option<&dyn HistoryCell> {
        (!self.parts.is_empty()).then_some(self)
    }

    fn heading(&self) -> String {
        if !self.finished {
            return "Thinking".into();
        }
        if let (Some(start), Some(end)) = (self.started_at_ms, self.completed_at_ms)
            && end >= start
        {
            let seconds = (end - start) / 1_000;
            return if seconds == 0 {
                "Thought for <1s".into()
            } else {
                format!("Thought for {seconds}s")
            };
        }
        "Thought".into()
    }

    fn body(&self) -> String {
        split_reasoning_summary_parts(&self.parts).1
    }
}

impl HistoryCell for InlineReasoning {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        let body = self.body();
        if body.trim().is_empty() {
            return Vec::new();
        }
        let mut lines = vec![HyperlinkLine::from(Line::from(self.heading()).dim())];
        lines.extend(ReasoningSummaryCell::render_body(
            body.trim(),
            &self.cwd,
            width,
            Style::default().dim(),
        ));
        crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines(
            &lines,
            RtOptions::new(width as usize)
                .initial_indent("  ".into())
                .subsequent_indent("  ".into()),
        )
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        raw_lines_from_source(self.body().trim())
    }
}

impl ReasoningSummaryCell {
    pub(crate) fn finish_inline(&mut self, mut inline: InlineReasoning) {
        if !inline.body().trim().is_empty() {
            inline.finished = true;
            self.inline = Some(inline);
        }
    }
}
