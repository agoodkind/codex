//! [ag] Keep inline image handles separate from the text used for scrollback.

use super::DynamicToolCallCell;
use super::DynamicToolCallOutputContentItem;
use crate::history_cell::ToolDetails;
use crate::history_cell::mcp::tool_content;
use crate::history_cell::tool_lines;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct DynamicMedia {
    pub(super) images: Vec<Arc<str>>,
    labels: BTreeMap<usize, String>,
}

impl std::fmt::Debug for DynamicMedia {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.labels.fmt(formatter)
    }
}

impl DynamicMedia {
    pub(super) fn new(items: Option<&[DynamicToolCallOutputContentItem]>) -> Self {
        let mut media = Self::default();
        for (index, item) in items.unwrap_or_default().iter().enumerate() {
            let (kind, url) = match item {
                DynamicToolCallOutputContentItem::InputText { .. } => continue,
                DynamicToolCallOutputContentItem::InputImage { image_url } => {
                    if image_url.starts_with("data:image/") {
                        media.images.push(Arc::clone(image_url));
                    }
                    ("image", image_url.as_ref())
                }
                DynamicToolCallOutputContentItem::InputAudio { audio_url } => {
                    ("audio", audio_url.as_str())
                }
            };
            if let Some((mime, _)) = url
                .strip_prefix("data:")
                .and_then(|data| data.split_once(';'))
            {
                media
                    .labels
                    .insert(index, format!("Returned {kind} ({mime})"));
            }
        }
        media
    }
}

impl DynamicToolCallCell {
    pub(super) fn details(&self, width: u16, input: bool) -> ToolDetails {
        let data = self
            .data
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let input = tool_content::arguments(Some(&data.arguments), width, input);
        let mut output = Vec::new();
        if let Some(items) = &data.output {
            for (index, item) in items.iter().enumerate() {
                let text = data.media.labels.get(&index).unwrap_or(item);
                tool_content::append_output(&mut output, text, width, /*structured*/ None);
            }
        }
        if output.is_empty() {
            let message = if data.is_active() {
                "Waiting for output"
            } else if data.output.is_some() {
                "(no output)"
            } else {
                "(output unavailable)"
            };
            output = tool_lines(message, width);
        }
        ToolDetails { output, input }
    }
}
