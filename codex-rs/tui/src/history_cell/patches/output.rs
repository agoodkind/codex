//! [ag] The terminal can display a patch before the app server reports its outcome.

use super::HistoryCell;
use super::HyperlinkLine;
use super::PatchFailureCell;
use super::PatchHistoryCell;
use super::tool_lines;
use std::sync::Arc;
use std::sync::OnceLock;

/// A live diff and its completion handler share a single result.
#[derive(Clone, Debug, Default)]
pub(crate) struct PatchOutput(Option<Arc<OnceLock<String>>>);

impl PatchOutput {
    pub(crate) fn complete(&self, output: String) {
        if let Some(slot) = &self.0 {
            slot.get_or_init(|| output);
        }
    }

    // Invalidate the pending layout when the result arrives, even for an open diff.
    pub(super) fn pending_tick(&self) -> Option<u64> {
        self.0
            .as_ref()
            .filter(|slot| slot.get().is_none())
            .map(|_| 0)
    }

    pub(super) fn lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.0
            .as_ref()
            .and_then(|slot| slot.get())
            .filter(|output| !output.is_empty())
            .map(|output| tool_lines(output, width))
            .unwrap_or_default()
    }
}

pub(crate) fn patch_output(stdout: Option<String>, stderr: Option<String>) -> String {
    let mut output = stdout.unwrap_or_default();
    if let Some(error) = stderr.filter(|text| !text.is_empty()) {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&error);
    }
    output
}

impl PatchHistoryCell {
    pub(crate) fn pending_output(&mut self) -> PatchOutput {
        self.output.0 = Some(Arc::new(OnceLock::new()));
        self.output.clone()
    }

    pub(crate) fn with_output(mut self, output: String) -> Self {
        self.pending_output().complete(output);
        self
    }
}

impl PatchFailureCell {
    pub(crate) fn tool_output(&self, width: u16) -> Vec<HyperlinkLine> {
        self.transcript_hyperlink_lines(width)
            .into_iter()
            .skip(1)
            .collect()
    }
}
