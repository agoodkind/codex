//! [ag] Format complete JSON sections without interpreting the surrounding tool log.

use crate::history_cell::tool_lines;
use crate::render::highlight::exceeds_highlight_limits;
use crate::render::highlight::highlight_code_to_lines;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines;
use crate::terminal_hyperlinks::annotate_web_urls;
use crate::wrapping::RtOptions;
use codex_utils_cli::sanitize_terminal_text;
use serde_json::Deserializer;
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

// Nested strings can start another parser with a fresh recursion limit.
const MAX_DEPTH: usize = 32;
const MAX_VALUES: usize = 8192;
const MAX_SECTIONS: usize = 256;

/// Return whether the displayed text already includes the structured result.
pub(in crate::history_cell) fn append_output(
    lines: &mut Vec<HyperlinkLine>,
    text: &str,
    width: u16,
    structured: Option<&Value>,
) -> bool {
    let mut included = structured.and_then(Value::as_str) == Some(text);
    if exceeds_highlight_limits(text.len(), text.lines().count()) {
        lines.extend(tool_lines(text, width));
        // Compare the serialized JSON even for objects and arrays.
        return included
            || structured.is_some_and(|value| {
                serde_json::to_string(value).is_ok_and(|encoded| encoded == text.trim())
            });
    }

    let mut remaining = MAX_VALUES;
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        included |= append_value(lines, &value, Some(text), width, structured, &mut remaining);
        return included;
    }

    // Only split at line boundaries. A malformed record must not consume the next one.
    let mut raw = text;
    let mut rest = text;
    let mut sections = 0;
    while !rest.is_empty() && sections < MAX_SECTIONS && remaining > 0 {
        let start = rest.trim_start_matches([' ', '\t']);
        if start.starts_with(['{', '[', '"']) {
            sections += 1;
            if let Some((value, tail)) = section(start) {
                lines.extend(tool_lines(&raw[..raw.len() - rest.len()], width));
                let original = &rest[..rest.len() - tail.len()];
                included |= append_value(
                    lines,
                    &value,
                    Some(original),
                    width,
                    structured,
                    &mut remaining,
                );
                raw = tail;
                rest = tail;
                continue;
            }
        }
        rest = rest.split_once('\n').map_or("", |(_, tail)| tail);
    }
    lines.extend(tool_lines(raw, width));
    included
}

fn section(text: &str) -> Option<(Value, &str)> {
    let mut stream = Deserializer::from_str(text).into_iter::<Value>();
    let value = stream.next()?.ok()?;
    let rest = text[stream.byte_offset()..].trim_start_matches([' ', '\t', '\r']);
    let tail = if rest.is_empty() {
        rest
    } else {
        rest.strip_prefix('\n')?
    };
    Some((value, tail))
}

pub(super) fn append_structured(lines: &mut Vec<HyperlinkLine>, value: &Value, width: u16) {
    let mut remaining = MAX_VALUES;
    append_value(lines, value, None, width, None, &mut remaining);
}

fn append_value(
    lines: &mut Vec<HyperlinkLine>,
    value: &Value,
    original: Option<&str>,
    width: u16,
    structured: Option<&Value>,
    remaining: &mut usize,
) -> bool {
    let inner = decoded(value);
    let result = inner.as_ref().unwrap_or(value);
    let Some(json) = layout(result, usize::from(width), 0, 0, remaining)
        .filter(|json| !exceeds_highlight_limits(json.len(), json.lines().count()))
    else {
        match original {
            Some(text) => lines.extend(tool_lines(text, width)),
            None => lines.extend(tool_lines(&value.to_string(), width)),
        }
        return structured == Some(value);
    };
    let safe = sanitize_terminal_text(json.into());
    let styled = highlight_code_to_lines(&safe, "json");
    lines.extend(adaptive_wrap_hyperlink_lines(
        &annotate_web_urls(styled),
        RtOptions::new(usize::from(width.max(1))),
    ));
    structured == Some(value) || structured == Some(result)
}

fn decoded(value: &Value) -> Option<Value> {
    let text = match value {
        Value::String(text) => text,
        Value::Array(values) if values.len() == 1 => wrapper_text(&values[0])?,
        _ => wrapper_text(value)?,
    }
    .trim();
    if !text.starts_with(['{', '[']) || exceeds_highlight_limits(text.len(), text.lines().count()) {
        return None;
    }
    serde_json::from_str(text).ok()
}

fn wrapper_text(value: &Value) -> Option<&str> {
    let fields = value.as_object()?;
    if fields.len() != 2 || !matches!(fields.get("type")?.as_str(), Some("text" | "input_text")) {
        return None;
    }
    fields.get("text")?.as_str()
}

fn layout(
    value: &Value,
    width: usize,
    depth: usize,
    prefix: usize,
    remaining: &mut usize,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    *remaining = remaining.checked_sub(1)?;
    let indent = "  ".repeat(depth);
    let mut items = Vec::new();
    let (open, close) = match value {
        Value::Object(fields) => {
            for (key, child) in fields {
                let inner = decoded(child);
                let child = inner.as_ref().unwrap_or(child);
                let key = serde_json::to_string(key).ok()?;
                let prefix = format!("{key}: ");
                let child = layout(child, width, depth + 1, prefix.width(), remaining)?;
                items.push(format!("{prefix}{child}"));
            }
            ('{', '}')
        }
        Value::Array(values) => {
            for child in values {
                let inner = decoded(child);
                let child = inner.as_ref().unwrap_or(child);
                items.push(layout(child, width, depth + 1, 0, remaining)?);
            }
            ('[', ']')
        }
        _ => return Some(value.to_string()),
    };
    let inline = items.join(", ");
    let comma = usize::from(depth > 0);
    if items.is_empty()
        || (!inline.contains('\n') && indent.len() + prefix + inline.width() + 2 + comma <= width)
    {
        return Some(format!("{open}{inline}{close}"));
    }

    let mut result = format!("{open}\n{indent}  ");
    let mut column = indent.len() + 2;
    for (index, item) in items.iter().enumerate() {
        let size = item.width();
        if index > 0 {
            result.push(',');
            if column + 2 + size < width && !item.contains('\n') && !item.starts_with(['{', '[']) {
                result.push(' ');
                column += 2;
            } else {
                result.push('\n');
                result.push_str(&indent);
                result.push_str("  ");
                column = indent.len() + 2;
            }
        }
        result.push_str(item);
        column = if item.contains('\n') {
            width
        } else {
            column + size
        };
    }
    result.push('\n');
    result.push_str(&indent);
    result.push(close);
    Some(result)
}
