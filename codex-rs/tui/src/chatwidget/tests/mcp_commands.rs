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
    let entries = [prompt.clone(), skill.clone()];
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
