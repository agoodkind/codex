//! [ag] Explain rejected requests and record the server that owns the conversation.

use super::AppServerSession;
use super::is_server_shutting_down_error;
use super::user_message_submission::server_updating;
use codex_app_server_client::TypedRequestError;
use codex_app_server_protocol::RequestId;
use codex_protocol::ThreadId;
use color_eyre::Report;
use serde_json::Value;
use std::error::Error;
use std::fmt::Write;

/// Keep diagnostics printable even when a remote service supplies control characters.
fn clean(text: String) -> String {
    let mut text = codex_secrets::redact_secrets(text);
    text.retain(|ch| !ch.is_control() || ch == '\n');
    text
}

fn causes(error: &dyn Error) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(next) = cause {
        let _ = write!(message, "\nCause: {next}");
        cause = next.source();
    }
    clean(message)
}

fn redact_data(data: &mut Value) {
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

impl AppServerSession {
    pub(super) fn request_failure(
        &self,
        thread: Option<ThreadId>,
        request: RequestId,
        mut error: TypedRequestError,
    ) -> Report {
        let details = self.record_failure(thread, request, &mut error);
        Report::new(error).wrap_err(details)
    }

    // [ag] The composer restores a refused submission and shows its existing update notice.
    pub(super) fn log_update_refusal(
        &self,
        thread: ThreadId,
        request: RequestId,
        mut error: TypedRequestError,
    ) -> TypedRequestError {
        if server_updating(&error) {
            let details = self.record_failure(Some(thread), request, &mut error);
            self.fork
                .request_status
                .set_refusal(self.backend_id.thread(thread), details);
        }
        error
    }

    fn record_failure(
        &self,
        thread: Option<ThreadId>,
        request: RequestId,
        error: &mut TypedRequestError,
    ) -> String {
        let updating = server_updating(error);
        let (method, explanation, message, code, data) = match error {
            TypedRequestError::Server { method, source } => {
                let explanation = if updating {
                    "The background server is updating. Retry after the update finishes."
                } else if is_server_shutting_down_error(source) {
                    "The background server is shutting down. Retry after Codex reconnects."
                } else {
                    "The server rejected the request."
                };
                source.message = clean(std::mem::take(&mut source.message));
                if let Some(data) = source.data.as_mut() {
                    redact_data(data);
                }
                (
                    method,
                    explanation,
                    source.message.clone(),
                    Some(source.code),
                    source.data.as_ref().map(Value::to_string),
                )
            }
            TypedRequestError::Transport { method, source } => (
                method,
                "Codex could not confirm the result because communication with the server failed.",
                causes(source),
                None,
                None,
            ),
            TypedRequestError::Deserialize { method, source } => (
                method,
                "Codex could not read the server response.",
                causes(source),
                None,
                None,
            ),
        };
        let assignment = thread.and_then(|id| {
            self.fork
                .request_status
                .assignment(self.backend_id.thread(id))
        });
        let daemon_updating = self.fork.request_status.updating(self.backend_id);
        let server = assignment.as_ref().map(|status| status.version.as_str());
        let connection = self
            .server_version()
            .or(self.fork.request_status.connection.as_deref());
        let cli = codex_build_info::runtime_version();
        let mut details = format!("{explanation}\nMethod: {method}");
        if let Some(server) = server {
            let _ = write!(details, "\nServer: {server}");
        } else if let Some(version) = connection {
            let _ = write!(details, "\nConnection: {version}");
        }
        let _ = write!(details, "\nCLI: {cli}\nError: {message}");
        if let Some(code) = code {
            let _ = write!(details, "\nCode: {code}");
        }
        if let Some(data) = &data {
            let _ = write!(details, "\nData: {data}");
        }
        // Keep request payloads and server credentials out of structured logs.
        tracing::warn!(
            method = %method,
            request_id = %request,
            thread_id = thread.map(|id| id.to_string()),
            cli_version = cli,
            server_version = server,
            connection_version = connection,
            daemon_updating,
            thread_updating = assignment.as_ref().map(|status| status.updating),
            retiring = assignment.as_ref().map(|status| status.retiring),
            error = %message,
            code,
            data,
            "{explanation}"
        );
        details
    }
}
