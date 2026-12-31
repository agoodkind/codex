//! [ag] Format complete JSON sections without interpreting the surrounding tool log.

use crate::history_cell::tool_lines;
use crate::render::highlight::exceeds_highlight_limits;
use crate::render::highlight::highlight_code_to_lines;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines;
use crate::terminal_hyperlinks::annotate_web_urls;
use crate::wrapping::RtOptions;
use codex_transcript_format::json::Output;
use codex_transcript_format::json::Section;
use codex_utils_cli::sanitize_terminal_text;
use serde_json::Value;

fn render(lines: &mut Vec<HyperlinkLine>, width: u16, section: Section<'_>) {
    match section {
        Section::Raw(text) => lines.extend(tool_lines(text, width)),
        Section::Json(json) => {
            let safe = sanitize_terminal_text(json.into());
            let styled = highlight_code_to_lines(&safe, "json");
            lines.extend(adaptive_wrap_hyperlink_lines(
                &annotate_web_urls(styled),
                RtOptions::new(usize::from(width.max(1))),
            ));
        }
    }
}

/// Return whether the displayed text already includes the structured result.
pub(in crate::history_cell) fn append_output(
    lines: &mut Vec<HyperlinkLine>,
    text: &str,
    width: u16,
    structured: Option<&Value>,
) -> bool {
    Output {
        width,
        exceeds_limits: exceeds_highlight_limits,
        emit: &mut |part| render(lines, width, part),
    }
    .append_output(text, structured)
}

pub(super) fn append_structured(lines: &mut Vec<HyperlinkLine>, value: &Value, width: u16) {
    Output {
        width,
        exceeds_limits: exceeds_highlight_limits,
        emit: &mut |part| render(lines, width, part),
    }
    .append_structured(value);
}
