use super::*;

pub(super) fn section(text: &str) -> Option<(Value, &str)> {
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

pub(super) fn decoded(value: &Value, exceeds_limits: fn(usize, usize) -> bool) -> Option<Value> {
    let text = match value {
        Value::String(text) => text,
        Value::Array(values) if values.len() == 1 => wrapper_text(&values[0])?,
        _ => wrapper_text(value)?,
    }
    .trim();
    if !text.starts_with(['{', '[']) || exceeds_limits(text.len(), text.lines().count()) {
        return None;
    }
    serde_json::from_str(text).ok()
}

pub(super) fn wrapper_text(value: &Value) -> Option<&str> {
    let fields = value.as_object()?;
    if fields.len() != 2 || !matches!(fields.get("type")?.as_str(), Some("text" | "input_text")) {
        return None;
    }
    fields.get("text")?.as_str()
}
