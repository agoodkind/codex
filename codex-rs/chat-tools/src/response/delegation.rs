use crate::NAMESPACE;
use codex_app_server_protocol::FunctionCallOutputKind;
use codex_app_server_protocol::ThreadItemPayload;
use codex_protocol::models::FunctionCallOutputBody;
use std::borrow::Cow;

pub fn delegated_prompt(source_thread_id: &str, prompt: &str) -> String {
    envelope(source_thread_id, prompt, None)
}

pub(crate) fn envelope(source_thread_id: &str, prompt: &str, source_chat: Option<&str>) -> String {
    let escape = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let relation = source_chat
        .map(|role| format!("  <source_chat>{}</source_chat>\n", escape(role)))
        .unwrap_or_default();
    format!(
        "<codex_delegation>\n  <source_thread_id>{}</source_thread_id>\n{relation}  <input>{}</input>\n</codex_delegation>",
        escape(source_thread_id),
        escape(prompt)
    )
}

pub(crate) fn parse_delegated_prompt(prompt: &str) -> Option<(String, String)> {
    let delegation = prompt.strip_prefix("<codex_delegation>\n  <source_thread_id>")?;
    let (source, fields) = delegation.split_once("</source_thread_id>\n  ")?;
    let (_, input) = codex_protocol::chat_relation::split_source_chat(fields);
    let delegated = input.strip_prefix("<input>")?;
    let delegated = delegated.strip_suffix("</input>\n</codex_delegation>")?;
    let unescape = |value: &str| {
        value
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    };
    Some((unescape(source), unescape(delegated)))
}

pub(super) fn parse_delegated_tool_output(item: &ThreadItemPayload) -> Option<(String, String)> {
    let ThreadItemPayload::FunctionCallOutput {
        name,
        namespace,
        output,
        kind,
        ..
    } = item
    else {
        return None;
    };
    if !matches!(
        namespace.as_deref(),
        Some(NAMESPACE | "codex_tui" | "codex_app")
    ) || !matches!(name.as_str(), "create_thread" | "send_message_to_thread")
    {
        return None;
    }
    match (kind, output) {
        (Some(FunctionCallOutputKind::Delegation), FunctionCallOutputBody::Text(text)) => {
            parse_delegated_prompt(text)
        }
        (None, _) => parse_delegated_prompt(output.to_text().as_deref()?),
        (Some(FunctionCallOutputKind::Delegation), FunctionCallOutputBody::ContentItems(_))
        | (Some(FunctionCallOutputKind::Automation | FunctionCallOutputKind::ToolResult), _) => {
            None
        }
    }
}

pub(super) fn marked_delegation_text(
    item: &ThreadItemPayload,
    display_input: fn(&str) -> Option<String>,
) -> Option<Cow<'_, str>> {
    let ThreadItemPayload::FunctionCallOutput {
        kind: Some(FunctionCallOutputKind::Delegation),
        output: FunctionCallOutputBody::Text(text),
        ..
    } = item
    else {
        return None;
    };
    let prompt = display_input(text)
        .map(Cow::Owned)
        .unwrap_or(Cow::Borrowed(text.as_str()));
    (!prompt.trim().is_empty()).then_some(prompt)
}
