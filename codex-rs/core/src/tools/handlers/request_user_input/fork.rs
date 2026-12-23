//! [ag] Asks questions in the background through OpenAI's asynchronous question handler.

use super::*;
use crate::tools::context::ToolOutput;
use crate::tools::handlers::request_user_input_async::RequestUserInputAsyncHandler;
use crate::tools::handlers::request_user_input_spec::AsyncUserToolNamespace;
use codex_protocol::request_user_input::RequestUserInputQuestion;

pub(super) const BACKGROUND_DESCRIPTION: &str = "Ask up to three questions and continue independent work. The tool acknowledges delivery. An answer or skip arrives separately. Never assume a choice.";

/// Create the same answerable message as the asynchronous question tool.
pub(super) async fn ask_in_background(
    mut invocation: ToolInvocation,
    questions: Vec<RequestUserInputQuestion>,
) -> Result<Box<dyn ToolOutput>, FunctionCallError> {
    let questions: Vec<_> = questions
        .into_iter()
        .map(|question| codex_protocol::items::AsyncUserInputQuestion {
            title: question.question,
            options: question.options.map(|items| {
                items
                    .into_iter()
                    .map(|item| {
                        if item.description.is_empty() || item.description == item.label {
                            item.label
                        } else {
                            format!("{}: {}", item.label, item.description)
                        }
                    })
                    .collect()
            }),
        })
        .collect();
    invocation.payload = ToolPayload::Function {
        arguments: serde_json::json!({ "questions": questions }).to_string(),
    };
    let handler = RequestUserInputAsyncHandler {
        namespace: AsyncUserToolNamespace::Functions,
        description: String::new(),
        parameters: None,
    };
    handler.handle(invocation).await
}
