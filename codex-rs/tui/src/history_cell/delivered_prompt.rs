//! Render delegated and scheduled prompts with a Markdown body and attribution when available.

use super::messages::normalize_whitespace_only_hyperlink_lines;
use super::*;
use crate::markdown_render::ListSpacing;
use codex_app_server_protocol::ThreadItemPayload;

// [ag] Claude messages use the existing delegated prompt history format.
mod claude;

#[derive(Debug)]
pub(crate) struct DeliveredPromptCell {
    message_id: Option<(String, super::thread_message::Message)>,
    heading: String,
    markdown: String,
}

impl DeliveredPromptCell {
    pub(crate) fn new(source_thread_id: &str, markdown: String) -> Self {
        if let Some(message) = claude::message(source_thread_id, &markdown) {
            return message;
        }
        Self {
            message_id: None,
            heading: format!("Sent by Codex from task {source_thread_id}"),
            markdown,
        }
    }

    pub(crate) fn from_tool_output(item: &ThreadItemPayload) -> Option<Self> {
        if let ThreadItemPayload::FunctionCallOutput {
            kind,
            namespace,
            name,
            output,
            ..
        } = item
            && let Some(instructions) =
                codex_state::automation_instructions(*kind, namespace.as_deref(), name, output)
        {
            return Some(Self {
                message_id: None,
                heading: "Sent by scheduled task".to_string(),
                markdown: instructions.to_owned(),
            });
        }
        if let Some((source, prompt)) = crate::dynamic_tools::parse_delegated_tool_output(item) {
            if let ThreadItemPayload::FunctionCallOutput {
                id, name, output, ..
            } = item
                && name == "send_message_to_thread"
                && let Some((sender, peer)) = super::thread_message::peer(&source)
            {
                let text = output.to_text()?;
                let (_, fields) = text.split_once("</source_thread_id>")?;
                let (relation, _) =
                    codex_protocol::chat_relation::split_source_chat(fields.trim_start());
                let label =
                    relation.map_or_else(|| peer.clone(), |role| format!("{peer} ({role})"));
                let message = super::thread_message::Message::chat(
                    sender,
                    "Received message from",
                    label,
                    prompt.clone(),
                );
                return Some(Self {
                    heading: message.heading(),
                    message_id: Some((id.clone(), message)),
                    markdown: prompt,
                });
            }
            return Some(Self::new(&source, prompt));
        }
        // The delegation kind alone says nothing about which thread sent it.
        let markdown = crate::dynamic_tools::marked_delegation_text(item)?.into_owned();
        Some(Self {
            message_id: None,
            heading: "Prompt".to_string(),
            markdown,
        })
    }

    pub(super) fn chat_message(&self) -> Option<&super::thread_message::Message> {
        self.message_id.as_ref().map(|(_, message)| message)
    }

    pub(crate) fn is_thread_message(&self) -> bool {
        self.message_id.is_some()
    }

    fn render_lines(&self, width: u16, list_spacing: ListSpacing) -> Vec<HyperlinkLine> {
        if width == 0 {
            return Vec::new();
        }

        if let Some(message) = self.chat_message() {
            return crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines(
                std::slice::from_ref(&message.title),
                RtOptions::new(usize::from(width)),
            );
        }
        let body_width = width.saturating_sub(2).max(1);
        let indent = "  ";
        let mut lines = crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines(
            &[HyperlinkLine::from(self.heading.clone())],
            RtOptions::new(usize::from(width))
                .initial_indent("• ".dim().into())
                .subsequent_indent(indent.into()),
        );
        lines.extend(normalize_whitespace_only_hyperlink_lines(
            prefix_hyperlink_lines(
                crate::markdown::render_markdown_for_viewport_with_list_spacing(
                    &self.markdown,
                    body_width,
                    list_spacing,
                ),
                indent.into(),
                indent.into(),
            ),
        ));
        lines
    }
}

impl HistoryCell for DeliveredPromptCell {
    fn tool_call_labels(&self) -> Vec<String> {
        self.message_id
            .iter()
            .map(|_| self.heading.clone())
            .collect()
    }

    fn activity_ids(&self) -> Vec<String> {
        self.message_id
            .iter()
            .map(|(id, _)| format!("thread-message:{id}"))
            .collect()
    }

    fn tool_details(&self, index: usize, width: u16, _input: bool) -> Option<ToolDetails> {
        if !self.is_thread_message() || index != 0 {
            return None;
        }
        let output = crate::markdown::render_markdown_for_viewport_with_list_spacing(
            &self.markdown,
            width.max(1),
            ListSpacing::Uniform,
        );
        Some(ToolDetails {
            input: None,
            output: normalize_whitespace_only_hyperlink_lines(output),
        })
    }

    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.render_lines(width, ListSpacing::AfterMultiline)
    }

    fn retained_hyperlink_lines(&self, width: u16, _detailed: bool) -> Vec<HyperlinkLine> {
        self.render_lines(width, ListSpacing::Uniform)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        std::iter::once(Line::from(self.heading.clone()))
            .chain(
                self.markdown
                    .lines()
                    .map(|line| Line::from(line.to_owned())),
            )
            .collect()
    }
}
