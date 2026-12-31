//! [ag] Inspect text in the selected execution environment without invoking a shell.

use super::ToolEnvironmentArgs;
use super::function_tool_environment;
use super::parse_arguments;
use super::selected_executor;
use crate::function_tool::FunctionCallError;
use crate::tools::context::FunctionToolOutput;
use crate::tools::context::ToolEnvironments;
use crate::tools::context::ToolInvocation;
use crate::tools::context::ToolPayload;
use crate::tools::context::boxed_tool_output;
use crate::tools::registry::CoreToolRuntime;
use crate::tools::registry::ToolExecutor;
use codex_exec_server::GetMetadataOptions;
use codex_exec_server::ReadFileOptions;
use codex_exec_server::WalkEntryKind;
use codex_exec_server::WalkOptions;
use codex_tools::JsonSchema;
use codex_tools::ResponsesApiTool;
use codex_tools::ToolName;
use codex_tools::ToolSpec;
use serde::Deserialize;
use std::collections::BTreeMap;

const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_RESULT_BYTES: usize = 32 * 1024;
const MAX_SEARCH_BYTES: u64 = 8 * MAX_FILE_BYTES;

#[derive(Clone, Copy)]
pub(crate) enum Inspection {
    Read,
    List,
    Search,
}

pub(crate) const TOOLS: [Inspection; 3] = [Inspection::Read, Inspection::List, Inspection::Search];

#[derive(Deserialize)]
struct Input {
    path: String,
    query: Option<String>,
}

impl Inspection {
    fn definition(self) -> (&'static str, &'static str) {
        match self {
            Self::Read => ("read_file", "Read a UTF-8 text file up to 1 MiB."),
            Self::List => ("list_directory", "List immediate directory entries."),
            Self::Search => (
                "search_files",
                "Find a literal string in a file or recursively in a directory. Search skips hidden directories and binary files. Narrow the path if results are incomplete.",
            ),
        }
    }

    async fn inspect(self, invocation: ToolInvocation) -> Result<String, FunctionCallError> {
        let ToolPayload::Function { arguments } = &invocation.payload else {
            return Err(FunctionCallError::RespondToModel(
                "Supply function arguments.".into(),
            ));
        };
        let Input { path, query } = parse_arguments(arguments)?;
        let env = selected_executor(&invocation.environments, &invocation.step_context)?;
        let error = |message: String| {
            FunctionCallError::RespondToModel(format!("Cannot inspect {path}: {message}"))
        };
        let root = env
            .cwd()
            .join(&path)
            .map_err(|err| error(err.to_string()))?;
        let sandbox = env.sandbox_context(None);
        let fs = env.environment().get_filesystem();
        if matches!(self, Self::List) {
            let mut entries = fs
                .read_directory(&root, Some(&sandbox))
                .await
                .map_err(|err| error(err.to_string()))?;
            entries.sort_by(|left, right| left.file_name.cmp(&right.file_name));
            let mut names = Vec::new();
            for entry in entries {
                let mut name = entry.file_name;
                if entry.is_directory {
                    name.push('/');
                }
                names.push(name);
            }
            return Ok(names.join("\n"));
        }
        let options = GetMetadataOptions {
            follow_symlinks: false,
        };
        let metadata = fs
            .get_metadata(&root, options, Some(&sandbox))
            .await
            .map_err(|err| error(err.to_string()))?;
        let mut incomplete = false;
        let mut paths = Vec::new();
        if matches!(self, Self::Search) && metadata.is_directory {
            let result = fs
                .walk(
                    &root,
                    WalkOptions {
                        max_depth: 12,
                        max_directories: 128,
                        max_entries: 512,
                        follow_directory_symlinks: false,
                        prune_hidden_directories: true,
                    },
                    Some(&sandbox),
                )
                .await
                .map_err(|err| error(err.to_string()))?;
            incomplete = result.truncated || !result.errors.is_empty();
            paths.extend(
                result
                    .entries
                    .into_iter()
                    .filter(|entry| entry.kind == WalkEntryKind::File)
                    .map(|entry| entry.path),
            );
        } else if metadata.is_file {
            paths.push(root);
        } else {
            return Err(error("Select a regular file.".into()));
        }

        let needle = match self {
            Self::Search => query
                .filter(|query| !query.is_empty())
                .ok_or_else(|| error("Provide a nonempty query.".into()))?,
            _ => String::new(),
        };
        let mut output = String::new();
        let mut remaining = MAX_SEARCH_BYTES;
        for file in paths {
            let info = fs
                .get_metadata(&file, options, Some(&sandbox))
                .await
                .map_err(|err| error(err.to_string()))?;
            if !info.is_file || info.size > MAX_FILE_BYTES || info.size > remaining {
                if matches!(self, Self::Read) {
                    return Err(error("Select a regular file up to 1 MiB.".into()));
                }
                incomplete = true;
                continue;
            }
            remaining -= info.size;
            let bytes = fs
                .read_file(
                    &file,
                    ReadFileOptions {
                        follow_symlinks: false,
                    },
                    Some(&sandbox),
                )
                .await
                .map_err(|err| error(err.to_string()))?;
            if matches!(self, Self::Read) {
                return String::from_utf8(bytes).map_err(|err| error(err.to_string()));
            }
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            for (index, line) in text.lines().enumerate() {
                if line.contains(&needle) {
                    output.push_str(&format!(
                        "{}:{}:{line}\n",
                        file.inferred_native_path_string(),
                        index + 1
                    ));
                    if output.len() > MAX_RESULT_BYTES {
                        return Ok(output);
                    }
                }
            }
        }
        if incomplete {
            output.push_str("Search was incomplete. Narrow the path or delegate a broader search.");
        } else if output.is_empty() {
            output.push_str("Search did not find a match.");
        }
        Ok(output)
    }
}

impl ToolExecutor<ToolInvocation> for Inspection {
    fn tool_name(&self) -> ToolName {
        ToolName::plain(self.definition().0)
    }

    fn spec(&self) -> ToolSpec {
        let (name, description) = self.definition();
        let mut properties = BTreeMap::from([
            (
                "path".into(),
                JsonSchema::string(Some("Path relative to the working directory.".into())),
            ),
            (
                "environment_id".into(),
                JsonSchema::string(Some(super::ENVIRONMENT_ID_DESCRIPTION.into())),
            ),
        ]);
        let mut required = vec!["path".into()];
        if matches!(self, Self::Search) {
            properties.insert(
                "query".into(),
                JsonSchema::string(Some("Literal text to find.".into())),
            );
            required.push("query".into());
        }
        ToolSpec::Function(ResponsesApiTool {
            name: name.into(),
            description: description.into(),
            parameters: JsonSchema::object(properties, Some(required), Some(false.into())),
            strict: false,
            defer_loading: None,
            output_schema: None,
        })
    }

    fn supports_parallel_tool_calls(&self) -> bool {
        true
    }

    fn handle(&self, invocation: ToolInvocation) -> codex_tools::ToolExecutorFuture<'_> {
        Box::pin(async move {
            let mut text = self.inspect(invocation).await?;
            if text.len() > MAX_RESULT_BYTES {
                text.truncate(text.floor_char_boundary(MAX_RESULT_BYTES));
                text.push_str("\nOutput truncated. Narrow the search or delegate the full review.");
            }
            Ok(boxed_tool_output(FunctionToolOutput::from_text(
                text,
                Some(true),
            )))
        })
    }
}

impl CoreToolRuntime for Inspection {
    fn is_builtin_control_tool(&self) -> bool {
        true
    }

    fn environments_for_input(
        &self,
        invocation: &ToolInvocation,
    ) -> Result<ToolEnvironments, FunctionCallError> {
        function_tool_environment(invocation, |args: ToolEnvironmentArgs| args.environment_id)
    }
}
