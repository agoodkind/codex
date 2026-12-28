use super::WebSearchCell;
use super::web_search_action_detail;
use crate::history_cell::ToolDetails;
use crate::history_cell::tool_lines;
use serde_json::Value;

impl WebSearchCell {
    pub(crate) fn has_results(&self) -> bool {
        self.results.is_some()
    }

    pub(crate) fn set_results(&mut self, results: Option<Vec<Value>>) {
        self.results = results;
    }

    pub(super) fn search_details(&self, width: u16, input: bool) -> ToolDetails {
        let output = match self.results.as_deref() {
            Some([]) => tool_lines("(no results)", width),
            Some(results) => results
                .iter()
                .flat_map(|result| match result {
                    Value::String(text) => tool_lines(text, width),
                    _ => tool_lines(&format!("{result:#}"), width),
                })
                .collect(),
            None if self.completed => tool_lines("(results unavailable)", width),
            None => tool_lines("Searching…", width),
        };
        let action = self
            .action
            .as_ref()
            .filter(|action| !web_search_action_detail(action).is_empty());
        let input = (action.is_some() || !self.query.is_empty()).then(|| {
            if !input {
                return Vec::new();
            }
            match action {
                Some(action) => tool_lines(&format!("{:#}", serde_json::json!(action)), width),
                None => tool_lines(&self.query, width),
            }
        });
        ToolDetails { output, input }
    }
}
