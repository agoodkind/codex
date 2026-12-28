//! [ag] Render tool arguments only when the reader opens Input.
use super::raw_lines_from_source;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines;
use crate::terminal_hyperlinks::annotate_web_urls;
use crate::wrapping::RtOptions;
use codex_utils_cli::sanitize_terminal_text;

pub(crate) struct ToolDetails {
    pub(crate) output: Vec<HyperlinkLine>,
    /// An empty vector means that the input is available but closed.
    pub(crate) input: Option<Vec<HyperlinkLine>>,
}

pub(crate) fn tool_lines(text: &str, width: u16) -> Vec<HyperlinkLine> {
    let text = sanitize_terminal_text(text.into());
    adaptive_wrap_hyperlink_lines(
        &annotate_web_urls(raw_lines_from_source(&text)),
        RtOptions::new(usize::from(width.max(1))),
    )
}
