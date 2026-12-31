//! [ag] The coordinator can submit text queries to the web search extension.
//! Models that reserve web.run for Code Mode reject its full schema as a direct tool.

use crate::function_tool::FunctionCallError;
use crate::tools::context::ToolInvocation;
use crate::tools::context::ToolPayload;
use crate::tools::handlers::extension_tools::ExtensionToolAdapter;
use crate::tools::handlers::parse_arguments;
use crate::tools::registry::CoreToolRuntime;
use crate::tools::registry::ToolExecutor;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolName;
use codex_tools::ToolSpec;
use serde::Deserialize;
use std::collections::BTreeMap;

pub(super) struct Search(pub(super) ExtensionToolAdapter);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    query: String,
}

const NAME: &str = "search_web";

impl ToolExecutor<ToolInvocation> for Search {
    fn tool_name(&self) -> ToolName {
        ToolName::plain(NAME)
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::Function(ResponsesApiTool {
            name: NAME.into(),
            description:
                "Search the web for a short text query. Cite sources with Markdown links to the original pages. Do not display internal search reference IDs.".into(),
            parameters: JsonSchema::object(
                BTreeMap::from([(
                    "query".into(),
                    JsonSchema::string(Some("Text to search for.".into())),
                )]),
                Some(vec!["query".into()]),
                Some(false.into()),
            ),
            strict: false,
            output_schema: None,
            defer_loading: None,
        })
    }

    fn supports_parallel_tool_calls(&self) -> bool {
        true
    }

    fn handle(&self, mut invocation: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(async move {
            let ToolPayload::Function { arguments } = &mut invocation.payload else {
                return Err(FunctionCallError::RespondToModel(
                    "Provide a web search query.".into(),
                ));
            };
            let Query { query } = parse_arguments(arguments)?;
            if !codex_tool_policy::delegation::valid_web_query(&query) {
                return Err(FunctionCallError::RespondToModel(
                    "Enter a nonempty web search query.".into(),
                ));
            }
            *arguments = serde_json::json!({"search_query": [{"q": query}]}).to_string();
            invocation.tool_name = self.0.tool_name();
            self.0.handle(invocation).await
        })
    }
}

impl CoreToolRuntime for Search {}
