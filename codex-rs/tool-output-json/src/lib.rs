//! [ag] Split tool logs at complete JSON values and fit decoded sections to the available width.
use serde_json::Deserializer;
use serde_json::Value;
use unicode_width::UnicodeWidthStr;

#[cfg(test)]
mod tests;

// Nested strings can start another parser with a fresh recursion limit.
const MAX_DEPTH: usize = 32;
const MAX_VALUES: usize = 8192;
const MAX_SECTIONS: usize = 256;

pub enum Section<'a> {
    Raw(&'a str),
    Json(&'a str),
}

pub struct Output<'a> {
    pub width: u16,
    pub exceeds_limits: fn(usize, usize) -> bool,
    pub emit: &'a mut dyn FnMut(Section<'_>),
}

impl Output<'_> {
    /// Return whether the displayed text already includes the structured result.
    pub fn append_output(&mut self, text: &str, structured: Option<&Value>) -> bool {
        let mut included = structured.and_then(Value::as_str) == Some(text);
        if (self.exceeds_limits)(text.len(), text.lines().count()) {
            (self.emit)(Section::Raw(text));
            // Compare the serialized JSON even for objects and arrays.
            return included
                || structured.is_some_and(|value| {
                    serde_json::to_string(value).is_ok_and(|encoded| encoded == text.trim())
                });
        }

        let mut remaining = MAX_VALUES;
        if let Ok(value) = serde_json::from_str::<Value>(text) {
            included |= self.append_value(&value, Some(text), structured, &mut remaining);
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
                    (self.emit)(Section::Raw(&raw[..raw.len() - rest.len()]));
                    let original = &rest[..rest.len() - tail.len()];
                    included |=
                        self.append_value(&value, Some(original), structured, &mut remaining);
                    raw = tail;
                    rest = tail;
                    continue;
                }
            }
            rest = rest.split_once('\n').map_or("", |(_, tail)| tail);
        }
        (self.emit)(Section::Raw(raw));
        included
    }

    pub fn append_structured(&mut self, value: &Value) {
        let mut remaining = MAX_VALUES;
        self.append_value(value, None, None, &mut remaining);
    }

    fn append_value(
        &mut self,
        value: &Value,
        original: Option<&str>,
        structured: Option<&Value>,
        remaining: &mut usize,
    ) -> bool {
        let inner = decoded(value, self.exceeds_limits);
        let result = inner.as_ref().unwrap_or(value);
        let Some(json) = layout(
            result,
            usize::from(self.width),
            0,
            0,
            remaining,
            self.exceeds_limits,
        )
        .filter(|json| !(self.exceeds_limits)(json.len(), json.lines().count())) else {
            match original {
                Some(text) => (self.emit)(Section::Raw(text)),
                None => (self.emit)(Section::Raw(&value.to_string())),
            }
            return structured == Some(value);
        };

        (self.emit)(Section::Json(&json));
        structured == Some(value) || structured == Some(result)
    }
}

mod decode; // [ag]
use decode::decoded;
use decode::section;

fn layout(
    value: &Value,
    width: usize,
    depth: usize,
    prefix: usize,
    remaining: &mut usize,
    exceeds_limits: fn(usize, usize) -> bool,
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
                let inner = decoded(child, exceeds_limits);
                let child = inner.as_ref().unwrap_or(child);
                let key = serde_json::to_string(key).ok()?;
                let prefix = format!("{key}: ");
                let child = layout(
                    child,
                    width,
                    depth + 1,
                    prefix.width(),
                    remaining,
                    exceeds_limits,
                )?;
                items.push(format!("{prefix}{child}"));
            }
            ('{', '}')
        }
        Value::Array(values) => {
            for child in values {
                let inner = decoded(child, exceeds_limits);
                let child = inner.as_ref().unwrap_or(child);
                items.push(layout(
                    child,
                    width,
                    depth + 1,
                    0,
                    remaining,
                    exceeds_limits,
                )?);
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
