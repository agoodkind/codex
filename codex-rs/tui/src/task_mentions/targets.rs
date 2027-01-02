use super::*;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::TerminalHyperlink;
use codex_protocol::user_input::TextElement;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Targets(Vec<(std::ops::Range<usize>, String)>);

pub(crate) fn target(path: &str) -> Option<(ThreadId, bool)> {
    let id = ThreadId::from_string(valid_thread_path(path)?).ok()?;
    Some((id, path.starts_with(CLOUD_THREAD_PREFIX)))
}

impl Targets {
    pub(crate) fn from_draft(
        text: &str,
        elements: &[TextElement],
        bindings: &[MentionBinding],
    ) -> Self {
        let mut bindings = bindings.iter().peekable();
        let mut result = Self::default();
        for element in elements {
            let r = &element.byte_range;
            let range = r.start..r.end;
            if let Some(label) = text.get(range.clone())
                && let Some(binding) =
                    bindings.next_if(|b| label.strip_prefix(b.sigil) == Some(b.mention.as_str()))
                && binding.sigil == '@'
                && target(&binding.path).is_some()
            {
                result.0.push((range, binding.path.clone()));
            }
        }
        result
    }
    pub(crate) fn visible(mut self, text: &str) -> Self {
        let (visible, offset) = crate::user_prompt::extract_prompt_request_with_offset(text);
        self.0.retain_mut(|(r, _)| {
            if r.start < offset || r.end > offset + visible.len() {
                return false;
            }
            *r = r.start - offset..r.end - offset;
            true
        });
        self
    }
    pub(super) fn push(&mut self, range: std::ops::Range<usize>, binding: MentionBinding) {
        if binding.sigil == '@' && target(&binding.path).is_some() {
            self.0.push((range, binding.path));
        }
    }
    pub(crate) fn annotate(&self, text: &str, mut lines: Vec<HyperlinkLine>) -> Vec<HyperlinkLine> {
        for (range, path) in &self.0 {
            let Some(prefix) = text.get(..range.start) else {
                continue;
            };
            let Some(label) = text.get(range.clone()) else {
                continue;
            };
            let Some(line) = lines.get_mut(prefix.matches('\n').count()) else {
                continue;
            };
            let start = prefix.rsplit('\n').next().unwrap_or_default().width();
            let end = start + label.width();
            line.hyperlinks
                .retain(|link| link.columns.end <= start || link.columns.start >= end);
            line.hyperlinks
                .push(TerminalHyperlink::web(start..end, path.clone()));
            line.hyperlinks.sort_by_key(|link| link.columns.start);
        }
        lines
    }
}
