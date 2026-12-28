//! [ag] Render one tool result without copying the invocation or neighboring calls.

use super::McpToolCallCell;
use crate::history_cell::ToolDetails;
use crate::history_cell::tool_lines;
use crate::terminal_hyperlinks::HyperlinkLine;
use rmcp::model::ContentBlock;
use rmcp::model::ResourceContents;
use serde_json::Value;
use std::sync::Arc;

pub(super) enum BlockDetail {
    TextResource(String),
    Media {
        label: String,
        image: Option<Arc<str>>,
    },
}

impl std::fmt::Debug for BlockDetail {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::TextResource(_) => "TextResource",
            Self::Media { label, .. } => label,
        })
    }
}

impl BlockDetail {
    pub(super) fn from_block(parsed: Option<&ContentBlock>, raw: &Value) -> Option<Self> {
        let (label, image) = match parsed {
            Some(ContentBlock::Image(image)) => (
                format!("Returned image ({})", image.mime_type),
                Some(Arc::from(image.data.as_str())),
            ),
            Some(ContentBlock::Audio(audio)) => {
                (format!("Returned audio ({})", audio.mime_type), None)
            }
            Some(ContentBlock::Resource(resource)) => match &resource.resource {
                ResourceContents::TextResourceContents { text, .. } => {
                    return Some(Self::TextResource(text.clone()));
                }
                ResourceContents::BlobResourceContents {
                    uri,
                    mime_type,
                    blob,
                    ..
                } => {
                    let mime = mime_type.as_deref().unwrap_or("binary");
                    let image = mime.starts_with("image/").then(|| Arc::from(blob.as_str()));
                    (format!("Embedded resource ({mime}): {uri}"), image)
                }
                _ => return None,
            },
            // Do not print malformed media as a JSON object containing the entire binary payload.
            None if matches!(raw["type"].as_str(), Some("image" | "audio"))
                || raw["resource"].get("blob").is_some() =>
            {
                ("Invalid media block".to_owned(), None)
            }
            _ => return None,
        };
        Some(Self::Media { label, image })
    }
}

impl McpToolCallCell {
    pub(super) fn inline_images(&self) -> Vec<Arc<str>> {
        let Some(Ok(result)) = &self.result else {
            return Vec::new();
        };
        result
            .content
            .iter()
            .filter_map(|block| match &block.detail {
                Some(BlockDetail::Media { image, .. }) => image.clone(),
                _ => None,
            })
            .collect()
    }

    pub(super) fn details(&self, width: u16, input: bool) -> ToolDetails {
        let input = arguments(self.invocation.arguments.as_ref(), width, input);
        let mut output = Vec::new();
        match &self.result {
            Some(Ok(result)) => {
                let mut structured = result.structured_content.as_ref();
                for block in &result.content {
                    let text = match &block.detail {
                        Some(BlockDetail::TextResource(text)) => {
                            output.extend(tool_lines(block.render_full(), width));
                            Some(text.as_str())
                        }
                        Some(BlockDetail::Media { label, .. }) => {
                            output.extend(tool_lines(label, width));
                            block.text()
                        }
                        None => Some(block.render_full()),
                    };
                    if let Some(text) = text
                        && append_output(&mut output, text, width, structured)
                    {
                        structured = None;
                    }
                }
                if let Some(value) = structured {
                    output.extend(json_lines(value, width));
                }
                if output.is_empty() {
                    output = tool_lines("(no output)", width);
                }
            }
            Some(Err(error)) => output = tool_lines(&format!("Error: {error}"), width),
            None => {
                let status = if self.frozen {
                    "In progress at last update"
                } else {
                    "Waiting for output"
                };
                output = tool_lines(self.progress.as_deref().unwrap_or(status), width);
            }
        }
        ToolDetails { output, input }
    }
}

fn json_lines(value: &Value, width: u16) -> Vec<HyperlinkLine> {
    tool_lines(&format!("{value:#}"), width)
}

pub(in crate::history_cell) fn arguments(
    value: Option<&Value>,
    width: u16,
    input: bool,
) -> Option<Vec<HyperlinkLine>> {
    let value = value.filter(|value| !value.is_null())?;
    Some(if input {
        json_lines(value, width)
    } else {
        Vec::new()
    })
}

/// Return true when this text block already includes the structured result.
pub(in crate::history_cell) fn append_output(
    lines: &mut Vec<HyperlinkLine>,
    text: &str,
    width: u16,
    structured: Option<&Value>,
) -> bool {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        lines.extend(json_lines(&value, width));
        structured == Some(&value)
    } else {
        lines.extend(tool_lines(text, width));
        structured.and_then(Value::as_str) == Some(text)
    }
}

#[cfg(test)]
#[path = "mcp_details_tests.rs"]
mod tests;
