use super::*;
use serde_json::Value;
use serde_json::json;

fn dynamic_tool(
    namespace: Option<&str>,
    name: impl Into<String>,
    input_schema: Value,
    defer_loading: bool,
) -> DynamicToolSpec {
    let function = DynamicToolFunctionSpec {
        name: name.into(),
        description: "test".to_string(),
        input_schema,
        output_schema: None,
        defer_loading,
    };
    match namespace {
        Some(namespace) => {
            DynamicToolSpec::Namespace(codex_app_server_protocol::DynamicToolNamespaceSpec {
                name: namespace.to_string(),
                description: "test namespace".to_string(),
                tools: vec![DynamicToolNamespaceTool::Function(function)],
            })
        }
        None => DynamicToolSpec::Function(function),
    }
}

#[test]
fn validate_dynamic_tools_rejects_unsupported_input_schema() {
    let tools = vec![dynamic_tool(
        /*namespace*/ None,
        "my_tool",
        json!({"type": "null"}),
        /*defer_loading*/ false,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("invalid schema");
    assert!(err.contains("my_tool"), "unexpected error: {err}");
}

#[test]
fn validate_dynamic_tools_accepts_sanitizable_input_schema() {
    let tools = vec![dynamic_tool(
        /*namespace*/ None,
        "my_tool",
        // Missing `type` is common; core sanitizes these to a supported schema.
        json!({"properties": {}}),
        /*defer_loading*/ false,
    )];
    validate_dynamic_tools(&tools).expect("valid schema");
}

#[test]
fn validate_dynamic_tools_accepts_nullable_field_schema() {
    let tools = vec![dynamic_tool(
        /*namespace*/ None,
        "my_tool",
        json!({
            "type": "object",
            "properties": {
                "query": {"type": ["string", "null"]}
            },
            "required": ["query"],
            "additionalProperties": false
        }),
        /*defer_loading*/ false,
    )];
    validate_dynamic_tools(&tools).expect("valid schema");
}

#[test]
fn validate_dynamic_tools_accepts_same_name_in_different_namespaces() {
    let tools = vec![
        dynamic_tool(
            Some("codex_app"),
            "my_tool",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
            /*defer_loading*/ true,
        ),
        dynamic_tool(
            Some("other_app"),
            "my_tool",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
            /*defer_loading*/ true,
        ),
    ];
    validate_dynamic_tools(&tools).expect("valid schema");
}

#[test]
fn validate_dynamic_tools_accepts_responses_compatible_identifiers() {
    let tools = vec![dynamic_tool(
        Some("Codex-App_2"),
        "lookup-ticket_2",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ true,
    )];
    validate_dynamic_tools(&tools).expect("valid schema");
}

#[test]
fn validate_dynamic_tools_rejects_duplicate_name_in_same_namespace() {
    let function = || DynamicToolFunctionSpec {
        name: "my_tool".to_string(),
        description: "test".to_string(),
        input_schema: json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        output_schema: None,
        defer_loading: true,
    };
    let tools = vec![DynamicToolSpec::Namespace(
        codex_app_server_protocol::DynamicToolNamespaceSpec {
            name: "codex_app".to_string(),
            description: "test namespace".to_string(),
            tools: vec![
                DynamicToolNamespaceTool::Function(function()),
                DynamicToolNamespaceTool::Function(function()),
            ],
        },
    )];
    let err = validate_dynamic_tools(&tools).expect_err("duplicate name");
    assert!(err.contains("codex_app"), "unexpected error: {err}");
    assert!(err.contains("my_tool"), "unexpected error: {err}");
}

#[test]
fn validate_dynamic_tools_rejects_empty_namespace() {
    let tools = vec![dynamic_tool(
        Some(""),
        "my_tool",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ false,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("empty namespace");
    assert!(err.contains("namespace"), "unexpected error: {err}");
}

#[test]
fn validate_dynamic_tools_rejects_reserved_namespace() {
    let tools = vec![dynamic_tool(
        Some("mcp__server__"),
        "my_tool",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ false,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("reserved namespace");
    assert!(err.contains("reserved"), "unexpected error: {err}");
}

#[test]
fn validate_dynamic_tools_rejects_name_not_supported_by_responses() {
    let tools = vec![dynamic_tool(
        /*namespace*/ None,
        "lookup.ticket",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ false,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("invalid name");
    assert!(err.contains("lookup.ticket"), "unexpected error: {err}");
    assert!(
        err.contains("Responses API") && err.contains("^[a-zA-Z0-9_-]+$"),
        "unexpected error: {err}"
    );
}

#[test]
fn validate_dynamic_tools_rejects_namespace_not_supported_by_responses() {
    let tools = vec![dynamic_tool(
        Some("codex.app"),
        "lookup_ticket",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ true,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("invalid namespace");
    assert!(err.contains("codex.app"), "unexpected error: {err}");
    assert!(
        err.contains("Responses API") && err.contains("^[a-zA-Z0-9_-]+$"),
        "unexpected error: {err}"
    );
}

#[test]
fn validate_dynamic_tools_rejects_name_longer_than_responses_limit() {
    let long_name = "a".repeat(129);
    let tools = vec![dynamic_tool(
        /*namespace*/ None,
        long_name.clone(),
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ false,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("name too long");
    assert!(err.contains("at most 128"), "unexpected error: {err}");
    assert!(err.contains(&long_name), "unexpected error: {err}");
}

#[test]
fn validate_dynamic_tools_rejects_namespace_fields_over_limits() {
    let long_namespace = "a".repeat(65);
    let mut tools = vec![dynamic_tool(
        Some(&long_namespace),
        "lookup_ticket",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ true,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("namespace too long");
    assert!(err.contains("at most 64"), "unexpected error: {err}");
    assert!(err.contains(&long_namespace), "unexpected error: {err}");

    let DynamicToolSpec::Namespace(namespace) = &mut tools[0] else {
        unreachable!("expected namespace")
    };
    namespace.name = "tickets".to_string();
    namespace.description = "a".repeat(1025);
    let err = validate_dynamic_tools(&tools).expect_err("namespace description too long");
    assert!(err.contains("at most 1024"), "unexpected error: {err}");
}

#[test]
fn validate_dynamic_tools_rejects_reserved_responses_namespace() {
    let tools = vec![dynamic_tool(
        Some("functions"),
        "lookup_ticket",
        json!({
            "type": "object",
            "properties": {},
            "additionalProperties": false
        }),
        /*defer_loading*/ true,
    )];
    let err = validate_dynamic_tools(&tools).expect_err("reserved Responses namespace");
    assert!(err.contains("functions"), "unexpected error: {err}");
    assert!(err.contains("Responses API"), "unexpected error: {err}");
}
