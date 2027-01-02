//! [ag] Check daemon chat arguments before the server reads or modifies a thread.

use crate::response;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::HashSet;

const DEFAULT_LIST_LIMIT: u32 = 10;
pub const MAX_LIST_LIMIT: u32 = 50;
const DEFAULT_READ_TURN_LIMIT: u32 = 1;
pub const MAX_READ_TURN_LIMIT: u32 = 10;
pub const MAX_OUTPUT_CHARS: usize = 20_000;
pub const MAX_INPUT_BYTES: usize = 1_000;
const MAX_DELEGATED_INPUT_BYTES: usize = MAX_INPUT_BYTES + 256;
pub const MAX_WAIT_TARGETS: usize = 8;
pub const MAX_WAIT_TIMEOUT_MS: u64 = 120_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListArguments {
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadArguments {
    pub thread_id: String,
    pub cursor: Option<String>,
    pub item_cursor: Option<response::ItemCursor>,
    pub turn_limit: Option<u32>,
    pub include_outputs: Option<bool>,
    pub max_output_chars_per_item: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateArguments {
    pub prompt: String,
    pub title: Option<String>,
    pub model: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForkArguments {
    pub thread_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SendArguments {
    pub thread_id: String,
    pub prompt: String,
    pub model: Option<String>,
    // Older clients may still request queuing. All chat messages use active delivery.
    #[serde(rename = "queueWhenBusy")]
    _queue_when_busy: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchiveArguments {
    pub thread_id: Option<String>,
    pub archived: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TitleArguments {
    pub thread_id: Option<String>,
    pub title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitArguments {
    pub targets: Vec<WaitTarget>,
    pub timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaitTarget {
    pub thread_id: String,
    pub after_cursor: Option<String>,
}

pub fn parse_arguments<T: DeserializeOwned>(arguments: Value) -> Result<T, String> {
    serde_json::from_value(arguments).map_err(|error| format!("Invalid tool arguments: {error}"))
}

pub fn validate_prompt(prompt: &str, max_bytes: usize) -> Result<(), String> {
    if prompt.trim().is_empty() {
        return Err("prompt must not be empty".to_string());
    }
    if prompt.len() > max_bytes {
        return Err("prompt exceeded the maximum context budget".to_string());
    }
    Ok(())
}

fn same_thread_id(first: &str, second: &str) -> bool {
    ThreadId::from_string(first)
        .ok()
        .zip(ThreadId::from_string(second).ok())
        .is_some_and(|(first, second)| first == second)
}

impl ListArguments {
    pub fn limit(&self, archived: bool) -> Result<u32, String> {
        let limit = self.limit.unwrap_or(DEFAULT_LIST_LIMIT);
        if !(1..=MAX_LIST_LIMIT).contains(&limit) {
            return Err(format!("limit must be between 1 and {MAX_LIST_LIMIT}"));
        }
        if !archived && self.cursor.is_some() {
            return Err("list_threads does not accept a cursor".to_string());
        }
        Ok(limit)
    }
}

impl ReadArguments {
    pub fn limits(&self) -> Result<(u32, usize), String> {
        let turn_limit = self.turn_limit.unwrap_or(DEFAULT_READ_TURN_LIMIT);
        let output_chars = self
            .max_output_chars_per_item
            .unwrap_or(response::DEFAULT_OUTPUT_CHARS);
        if !(1..=MAX_READ_TURN_LIMIT).contains(&turn_limit) {
            return Err(format!(
                "turnLimit must be between 1 and {MAX_READ_TURN_LIMIT}"
            ));
        }
        if output_chars > MAX_OUTPUT_CHARS {
            return Err(format!(
                "maxOutputCharsPerItem must not exceed {MAX_OUTPUT_CHARS}"
            ));
        }
        Ok((turn_limit, output_chars))
    }
}

fn checked_prompt(source: &str, text: &str) -> Result<String, String> {
    validate_prompt(text, MAX_INPUT_BYTES)?;
    let prompt = response::delegated_prompt(source, text);
    validate_prompt(&prompt, MAX_DELEGATED_INPUT_BYTES)?;
    Ok(prompt)
}

fn validate_model(model: Option<&str>) -> Result<(), String> {
    if model.is_some_and(str::is_empty) {
        return Err("model must not be empty".to_string());
    }
    Ok(())
}

fn validate_title(title: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err("title must not be empty".to_string());
    }
    Ok(())
}

impl CreateArguments {
    pub fn prepare(&self, source: &str) -> Result<(String, Option<String>), String> {
        let prompt = checked_prompt(source, &self.prompt)?;
        let title = self.title.as_deref().map(str::trim);
        if let Some(title) = title {
            validate_title(title)?;
        }
        validate_model(self.model.as_deref())?;
        Ok((prompt, title.map(str::to_owned)))
    }
}

impl SendArguments {
    pub fn validate(&self) -> Result<(), String> {
        validate_model(self.model.as_deref())?;
        validate_prompt(&self.prompt, MAX_INPUT_BYTES)
    }

    pub fn prepare(&self, source: &str, source_chat: &str) -> Result<String, String> {
        let prompt = response::envelope(source, &self.prompt, Some(source_chat));
        validate_prompt(&prompt, MAX_DELEGATED_INPUT_BYTES)?;
        Ok(prompt)
    }
}

impl TitleArguments {
    pub fn into_parts(self, caller: String) -> Result<(String, String), String> {
        validate_title(&self.title)?;
        Ok((self.thread_id.unwrap_or(caller), self.title))
    }
}

impl ArchiveArguments {
    pub fn target(&self, caller: &str) -> Result<String, String> {
        let target = self.thread_id.as_deref().unwrap_or(caller);
        if self.archived && same_thread_id(target, caller) {
            return Err("cannot archive the calling task".to_string());
        }
        Ok(target.to_owned())
    }
}

impl WaitArguments {
    pub fn timeout(&self) -> Result<u64, String> {
        let timeout_ms = self.timeout_ms.unwrap_or(MAX_WAIT_TIMEOUT_MS);
        if self.targets.is_empty() || self.targets.len() > MAX_WAIT_TARGETS {
            return Err(format!(
                "targets must contain between 1 and {MAX_WAIT_TARGETS} tasks"
            ));
        }
        if timeout_ms > MAX_WAIT_TIMEOUT_MS {
            return Err(format!("timeoutMs must not exceed {MAX_WAIT_TIMEOUT_MS}"));
        }
        Ok(timeout_ms)
    }
}

/// Check each target immediately before the server subscribes to its status.
#[derive(Default)]
pub struct WaitTargets(HashSet<String>);

impl WaitTargets {
    pub fn insert(&mut self, target: &str, caller: ThreadId) -> Result<Option<ThreadId>, String> {
        let parsed = ThreadId::from_string(target).ok();
        if parsed == Some(caller) {
            return Err("wait_threads cannot wait on the calling task".to_string());
        }
        let canonical = parsed
            .map(|id| id.to_string())
            .unwrap_or_else(|| target.to_owned());
        if !self.0.insert(canonical) {
            return Err("wait_threads received duplicate target tasks".to_string());
        }
        Ok(parsed)
    }
}
