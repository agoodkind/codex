//! [ag] Verify invocation at the composer submission boundary.

use super::*;
use crate::mcp_commands::binding;
use crate::mcp_commands::requests;
use codex_app_server_protocol::McpCommand;
use codex_app_server_protocol::McpCommandArgument;

fn prompt() -> McpCommand {
    McpCommand {
        server: "docs".into(),
        name: "review".into(),
        description: None,
        skill_uri: None,
        arguments: vec![McpCommandArgument {
            name: "file".into(),
            required: true,
        }],
    }
}

#[test]
fn ag_mcp_prompt_arguments_and_bound_skill_select_the_correct_target() {
    let prompt = prompt();
    let skill = McpCommand {
        skill_uri: Some("skill://review/SKILL.md".into()),
        arguments: Vec::new(),
        ..prompt.clone()
    };
    let entries = [prompt, skill.clone()];
    let selection = MentionBinding {
        sigil: '$',
        mention: "docs:review".into(),
        path: binding(&skill),
    };
    let draft = "Use $docs:review here";
    assert!(requests("thread", &entries, draft, &[]).is_err());
    let selected = requests("thread", &entries, draft, std::slice::from_ref(&selection)).unwrap();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].skill_uri, skill.skill_uri);
    assert!(requests("thread", &entries[..1], draft, &[selection]).is_err());
    assert!(
        requests("thread", &entries, "/docs:review", &[])
            .unwrap()
            .is_empty()
    );
    for text in [
        r#"$docs:review "my report""#,
        r#"Use $docs:review "my report" now"#,
    ] {
        let args = requests("thread", &entries[..1], text, &[]).unwrap();
        assert_eq!(args[0].arguments["file"], "my report");
    }
}

#[tokio::test]
async fn ag_mcp_missing_argument_restores_the_draft() {
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.bottom_pane.set_mcp_commands(vec![prompt()]);
    let draft = "Inspect $docs:review";
    chat.submit_user_message(draft.into());
    assert!(chat.pending_image_submission.is_some());
    while let Some(event) = events.recv().await {
        if let AppEvent::ImagesPrepared(id) = event {
            chat.on_images_prepared(id);
            break;
        }
    }
    assert_eq!(chat.bottom_pane.composer_text(), draft);
    assert!(ops.try_recv().is_err());
}

#[tokio::test]
async fn ag_mcp_replay_restores_only_the_original_draft() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    let draft = r#"Check $docs:review "my report" with $docs:style"#;
    let items = [
        UserInput::Text {
            text: "MCP instructions from docs:review:\nReview instructions\n\n".into(),
            text_elements: vec![],
        },
        UserInput::Text {
            text: "MCP instructions from docs:style:\nStyle instructions\n\n".into(),
            text_elements: vec![],
        },
        UserInput::Text {
            text: draft.into(),
            text_elements: vec![
                TextElement::new((6..18).into(), Some("$docs:review".into())).into(),
            ],
        },
    ];
    let display = ChatWidget::user_message_display_from_inputs(&items);
    assert_eq!(display.message, draft);
    assert_eq!(display.text_elements[0].byte_range, (6..18).into());
    chat.on_committed_user_message(&items, None, true, "turn");
    chat.handle_key_event(KeyCode::Up.into());
    assert_eq!(chat.composer_text_with_pending(), draft);
}

#[test]
fn ag_mcp_ide_context_keeps_the_command_editable() {
    let draft = "λ $docs:review";
    let mut items = vec![UserInput::Text {
        text: draft.into(),
        text_elements: vec![
            TextElement::new((3..draft.len()).into(), Some("$docs:review".into())).into(),
        ],
    }];
    let heading = crate::user_prompt::apply_prompt_context_to_user_input("Open file", &mut items);
    let offset = crate::chatwidget::mcp_commands::apply_context(
        &mut items,
        Some(heading),
        "Review instructions\n",
    )
    .unwrap();
    let UserInput::Text { text, .. } = &items[0] else {
        panic!("Expected a text request");
    };
    assert_eq!(&text[..offset], "Open file\nReview instructions\n");
    assert_eq!(
        &text[offset..],
        format!("## My request for Codex:\n{draft}")
    );
    let display = ChatWidget::user_message_display_from_inputs(&items);
    let range = &display.text_elements[0].byte_range;
    assert_eq!(&display.message[range.start..range.end], "$docs:review");
}

#[test]
fn ag_mcp_replay_keeps_quoted_guides() {
    let guide = "MCP instructions from docs:review:\nExample\n\n";
    let input = |text: &str| UserInput::Text {
        text: text.into(),
        text_elements: vec![],
    };
    let quote = format!("{guide}Explain $docs:review");
    let display = ChatWidget::user_message_display_from_inputs(&[input(&quote)]);
    assert_eq!(display.message, quote);
    for text in ["Explain this", "$docs:reviewer", r"\$docs:review"] {
        let display = ChatWidget::user_message_display_from_inputs(&[input(guide), input(text)]);
        assert_eq!(display.message, format!("{guide}{text}"));
    }
}
