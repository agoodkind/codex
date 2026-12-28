use super::ViewImageHistoryCell;
use crate::history_cell::ToolDetails;
use crate::history_cell::tool_lines;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines;
use crate::wrapping::RtOptions;
use codex_app_server_protocol::GeneratedImageRef;
use codex_app_server_protocol::ImageGenerationFailure;
use codex_app_server_protocol::ImageGenerationItem;
use std::sync::Arc;

impl ViewImageHistoryCell {
    pub(super) fn view_details(&self, width: u16) -> ToolDetails {
        let mut line = HyperlinkLine::from(self.path_label.clone());
        if let Some(link) = &self.link {
            line.hyperlinks.push(link.with_columns(0..line.width()));
        }
        ToolDetails {
            output: adaptive_wrap_hyperlink_lines(
                &[line],
                RtOptions::new(usize::from(width.max(1))),
            ),
            input: None,
        }
    }
}

#[derive(Default)]
pub(super) struct GenerationDetails {
    prompt: Option<String>,
    failure: Option<ImageGenerationFailure>,
    pub(super) inline: Option<Arc<str>>,
}

impl std::fmt::Debug for GenerationDetails {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GenerationDetails")
            .field("has_image", &self.inline.is_some())
            .finish_non_exhaustive()
    }
}

impl GenerationDetails {
    pub(super) fn new(item: &ImageGenerationItem) -> Self {
        // Saved images already appear beside the final answer.
        if item.status == "completed"
            && (item.saved_path_uri.is_some()
                || item.saved_path.is_some()
                || item.saved_path_display.is_some())
        {
            return Self::default();
        }
        Self {
            prompt: item.revised_prompt.clone(),
            failure: item.failure.clone(),
            inline: match &item.image {
                GeneratedImageRef::Inline { result } if !result.is_empty() => {
                    Some(Arc::clone(result))
                }
                _ => None,
            },
        }
    }

    pub(super) fn render(&self, width: u16, input: bool) -> ToolDetails {
        let output = match &self.failure {
            Some(failure) => tool_lines(&format!("{:#}", serde_json::json!(failure)), width),
            None if self.inline.is_some() => tool_lines("Returned image", width),
            None => tool_lines("(output unavailable)", width),
        };
        let input = self.prompt.as_deref().map(|prompt| {
            if input {
                tool_lines(prompt, width)
            } else {
                Vec::new()
            }
        });
        ToolDetails { output, input }
    }
}
