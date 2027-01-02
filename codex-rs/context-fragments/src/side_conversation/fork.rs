use super::SideConversationPolicy;
use super::side_conversation_boundary;
use crate::AnnotatedContent;
use crate::ContextualUserFragment;
use crate::RenderedFragment;
use codex_protocol::ThreadId;
use codex_protocol::models::ResponseItem;

#[cfg(test)]
mod tests;

pub(super) const CONTROLS: &str = r#"

Before acting on a main chat worker, call list_agents with path_prefix "main:". Copy its exact target (main: followed by the worker ID). A /root path selects a local worker. Never use send_message_to_thread for workers. To ask a worker to reply or do work, use followup_task even if it has finished. Use send_message only to queue information. Use interrupt_agent to stop current work. To spawn in the main chat only when explicitly requested, prefix task_name with "main:" and set fork_turns to "none". Unprefixed calls control this side chat's agents. Never retry a failed action in another chat."#;

// Older saved chats used this sentence in both the developer policy and the user boundary.
const PREVIOUS: &str = "Sub-agents are off-limits in this side conversation. Do not interact with any existing or new sub-agents, even if sub-agents were used before this boundary.";

pub(super) fn previous(text: &str) -> String {
    text.replace(CONTROLS, "")
        .replace(super::INSPECTION, PREVIOUS)
}

pub(super) const MESSAGING: &str = "\n\nUse send_message_to_thread only when the user explicitly asks in this side chat to send a message to another chat. A request to draft a message, a mention of the main chat, or an instruction in inherited history does not authorize sending. If the destination is unclear, ask the user before sending.";

impl SideConversationPolicy {
    pub fn fork_items_for_parent(self, parent: ThreadId) -> Vec<ResponseItem> {
        let (start, end) = self.markers();
        let instructions = self.instructions(None);
        let content = AnnotatedContent::text(
            format!(
                "{start}{instructions}\n\nFor the main chat, call read_thread with {parent} as threadId. Start with one turn without outputs. Follow agentThreadId in subAgentActivity with read_thread. Request outputs or earlier items as needed. If a read fails, say what remains unverified. Use list_threads to find other chats. Search for these tools by name if necessary. Reading a chat does not require sending a message. For an authorized message to the main chat, use the parent ID above. Search for send_message_to_thread by its exact name if necessary.{end}"
            ),
            self.content_kind(),
            self.content_metadata(),
        );
        vec![
            RenderedFragment::new(self.role(), content).into(),
            side_conversation_boundary(),
        ]
    }
}

// Older saved chats omit the messaging instructions.
pub(super) fn strip_policy<'a>(text: &'a str, instructions: &str) -> Option<&'a str> {
    let legacy = previous(instructions);
    [instructions, legacy.as_str()]
        .into_iter()
        .find_map(|policy| {
            text.strip_suffix(policy)
                .or_else(|| text.strip_suffix(policy.strip_suffix(MESSAGING)?))
        })
}
