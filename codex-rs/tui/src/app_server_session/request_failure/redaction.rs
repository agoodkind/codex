use serde_json::Value;
use std::error::Error;
use std::fmt::Write;

/// Keep diagnostics printable even when a remote service supplies control characters.
pub(super) fn clean(text: String) -> String {
    let mut text = codex_secrets::redact_secrets(text);
    text.retain(|ch| !ch.is_control() || ch == '\n');
    text
}

pub(super) fn causes(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        let _ = write!(message, "\nCause: {next}");
        cause = next.source();
    }
    clean(message)
}

pub(super) fn redact_data(data: &mut Value) {
    match data {
        Value::Object(fields) => {
            for (key, value) in fields {
                let key = key.to_ascii_lowercase().replace(['-', '_'], "");
                if [
                    "token",
                    "password",
                    "secret",
                    "credential",
                    "authorization",
                    "cookie",
                    "apikey",
                ]
                .iter()
                .any(|sensitive| key.contains(sensitive))
                    || matches!(
                        key.as_str(),
                        "input" | "params" | "prompt" | "headers" | "environment" | "env"
                    )
                {
                    *value = Value::String("[REDACTED]".into());
                } else {
                    redact_data(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_data),
        Value::String(text) => *text = clean(std::mem::take(text)),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
