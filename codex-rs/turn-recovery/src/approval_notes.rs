#[derive(Default)]
pub struct ApprovalNotes(Vec<String>);

impl ApprovalNotes {
    pub fn executed(&mut self, tool: &str, call_id: &str, success: bool, output: &str) {
        let status = if success { "succeeded" } else { "failed" };
        self.0.push(format!(
            "The user approved interrupted codex_threads::{tool} (call_id: {call_id}) after the server restarted. Codex executed it once and it {status} with result: {output}. Do not repeat this tool call for the same request."
        ));
    }

    pub fn failed(&mut self, tool: &str, call_id: &str, err: &impl std::fmt::Display) {
        self.0.push(format!(
            "The user approved interrupted codex_threads::{tool} (call_id: {call_id}) after the server restarted, but execution failed: {err}."
        ));
    }

    pub fn declined(&mut self, tool: &str, call_id: &str) {
        self.0.push(format!(
            "The user declined interrupted codex_threads::{tool} (call_id: {call_id}) after the server restarted. Do not execute or repeat this action."
        ));
    }

    pub fn finish(self) -> Option<String> {
        (!self.0.is_empty()).then(|| self.0.join("\n"))
    }
}
