use codex_app_server_protocol::FunctionCallOutputKind;
use codex_protocol::models::FunctionCallOutputBody;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::models::ResponseItem;
use codex_protocol::turn_input::AnnotatedResponseItem;
use codex_protocol::turn_input::ResponseItemAnnotations;
use codex_protocol::turn_input::TurnInput;

pub fn input(namespace: &str, tool_name: &str, prompt: String) -> TurnInput {
    TurnInput::AnnotatedResponseItem(AnnotatedResponseItem {
        item: ResponseItem::FunctionCallOutput {
            id: None,
            call_id: None,
            name: Some(tool_name.to_string()),
            namespace: Some(namespace.to_owned()),
            output: FunctionCallOutputPayload {
                body: FunctionCallOutputBody::Text(prompt),
                success: None,
            },
            internal_chat_message_metadata_passthrough: None,
        },
        annotations: ResponseItemAnnotations {
            retain: true,
            kind: Some(FunctionCallOutputKind::Delegation),
        },
    })
}
