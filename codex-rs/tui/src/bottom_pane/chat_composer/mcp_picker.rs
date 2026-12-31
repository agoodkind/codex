//! [ag] The dollar picker lists MCP prompts and skills from the active chat.

use super::ActivePopup;
use super::ChatComposer;
use super::MentionItem;
use crate::mcp_commands::binding;
use crate::mcp_commands::label;
use codex_app_server_protocol::McpCommand;

impl ChatComposer {
    pub(in crate::bottom_pane) fn mcp_commands(&self) -> &[McpCommand] {
        self.fork.mcp_commands.as_deref().unwrap_or_default()
    }

    pub(in crate::bottom_pane) fn set_mcp_commands(&mut self, commands: Vec<McpCommand>) {
        if self.fork.mcp_commands.as_ref() == Some(&commands) {
            return;
        }
        self.fork.mcp_commands = Some(commands);
        // A refresh can reorder rows while the user chooses a mention.
        let mention = match &self.popups.active {
            ActivePopup::Skill(popup) => {
                popup.selected_mention().and_then(|item| item.path.clone())
            }
            _ => None,
        };
        self.sync_popups();
        if let ActivePopup::Skill(popup) = &mut self.popups.active
            && let Some(path) = mention
        {
            popup.restore_selection(&path);
        }
    }
}

/// MCP command names can include a colon between the server and command.
pub(super) fn mention_token(insert_text: &str) -> Option<(char, String)> {
    insert_text
        .strip_prefix('$')
        .map(|name| ('$', name.to_owned()))
}

pub(super) fn mention_item(command: &McpCommand) -> MentionItem {
    let display_name = label(command);
    let tag = if command.skill_uri.is_some() {
        "[MCP Skill]"
    } else {
        "[MCP Prompt]"
    };
    MentionItem {
        insert_text: format!("${display_name}"),
        display_name,
        description: command.description.clone(),
        search_terms: vec![command.name.clone(), command.server.clone()],
        path: Some(binding(command)),
        category_tag: Some(tag.to_string()),
        sort_rank: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::super::InputResult;
    use super::super::tests::new_test_composer;
    use super::super::tests::test_skill_metadata;
    use super::*;
    use crate::app_event::AppEvent;
    use crate::mention_codec::HistoryMentionMode;
    use crate::mention_codec::LinkedMention;
    use crate::mention_codec::decode_history_mentions_with_at_mentions;
    use crate::mention_codec::encode_history_mentions_at_elements;
    use crossterm::event::KeyCode;
    use crossterm::event::KeyEvent;
    use crossterm::event::KeyModifiers;
    use pretty_assertions::assert_eq;

    fn prompt(server: &str) -> McpCommand {
        McpCommand {
            server: server.to_string(),
            name: "tack_getting_started".to_string(),
            description: Some("Orientation guide for Tack MCP.".into()),
            arguments: Vec::new(),
            skill_uri: None,
        }
    }

    fn press(composer: &mut ChatComposer, key: KeyCode) -> InputResult {
        composer
            .handle_key_event(KeyEvent::new(key, KeyModifiers::NONE))
            .0
    }

    #[test]
    fn ag_mcp_mentions_preserve_server_and_history() {
        let (mut composer, _rx) = new_test_composer();
        composer.set_skill_mentions(Some(vec![test_skill_metadata("writing")]));
        let prompt = prompt("tack");
        let skill = McpCommand {
            server: "docs".into(),
            name: "pdf".into(),
            skill_uri: Some("skill://pdf/SKILL.md".into()),
            description: Some("Read PDF files.".into()),
            arguments: Vec::new(),
        };
        composer.set_mcp_commands(vec![prompt.clone(), skill.clone()]);
        composer.insert_str("Use $");
        let ActivePopup::Skill(popup) = &composer.popups.active else {
            panic!("expected the dollar picker");
        };
        assert_eq!(
            popup.selected_mention().unwrap().category_tag.as_deref(),
            Some("[MCP Skill]")
        );
        composer.insert_str("tack:ta");
        let ActivePopup::Skill(popup) = &composer.popups.active else {
            panic!("expected the dollar picker");
        };
        assert_eq!(
            popup.selected_mention().unwrap().category_tag.as_deref(),
            Some("[MCP Prompt]")
        );
        assert_eq!(press(&mut composer, KeyCode::Enter), InputResult::None);
        assert_eq!(composer.current_text(), "Use $tack:tack_getting_started ");
        composer.insert_str("and $pdf");
        assert_eq!(press(&mut composer, KeyCode::Tab), InputResult::None);
        let InputResult::Submitted {
            text,
            text_elements,
        } = press(&mut composer, KeyCode::Enter)
        else {
            panic!("expected the edited message");
        };
        assert_eq!(text, "Use $tack:tack_getting_started and $docs:pdf");
        let mentions: Vec<_> = composer
            .take_recent_submission_mention_bindings()
            .into_iter()
            .map(|item| LinkedMention {
                sigil: item.sigil,
                mention: item.mention,
                path: item.path,
            })
            .collect();
        assert_eq!(mentions.len(), 2);
        assert_eq!(mentions[0].path, binding(&prompt));
        assert_eq!(mentions[1].path, binding(&skill));
        let saved = encode_history_mentions_at_elements(
            &text,
            &mentions,
            &text_elements,
            HistoryMentionMode::Standard,
        );
        let decoded = decode_history_mentions_with_at_mentions(&saved, true);
        assert_eq!(decoded.text, text);
        assert_eq!(decoded.mentions, mentions);
    }

    #[test]
    fn ag_mcp_entries_only_appear_in_the_dollar_picker() {
        let (mut composer, mut events) = new_test_composer();
        composer.set_mcp_commands(vec![prompt("tack")]);
        composer.insert_str("/");
        let ActivePopup::Command(popup) = &composer.popups.active else {
            panic!("expected the command picker");
        };
        assert!(
            !popup
                .filtered_items()
                .iter()
                .any(|item| item.command() == "tack:tack_getting_started")
        );
        composer.insert_str("tack:ta");
        assert!(!composer.popup_active());
        assert!(
            !std::iter::from_fn(|| events.try_recv().ok())
                .any(|event| matches!(event, AppEvent::RefreshMcpCommands))
        );
        composer.set_text_content(String::new(), Vec::new(), Vec::new());
        composer.insert_str("$tack:ta");
        assert_eq!(press(&mut composer, KeyCode::Tab), InputResult::None);
        assert_eq!(composer.current_text(), "$tack:tack_getting_started ");
    }

    #[test]
    fn ag_mcp_refresh_keeps_the_selected_server() {
        let (mut composer, mut events) = new_test_composer();
        composer.set_mcp_commands(vec![prompt("tack")]);
        composer.insert_str("$");
        assert!(matches!(
            events.try_recv(),
            Ok(AppEvent::RefreshMcpCommands)
        ));
        composer.set_mcp_commands(vec![prompt("another"), prompt("tack")]);
        assert_eq!(press(&mut composer, KeyCode::Enter), InputResult::None);
        assert_eq!(composer.current_text(), "$tack:tack_getting_started ");
    }
}
