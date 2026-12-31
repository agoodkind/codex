use super::*;
use rmcp::model::GetPromptResult;
use rmcp::model::GetSkillResult;
use rmcp::model::ListPromptsResult;
use rmcp::model::ListSkillsResult;
use rmcp::model::PromptArgument;
use rmcp::model::PromptMessage;
use rmcp::model::Role;
use rmcp::model::Skill;
use rmcp::model::SkillFrontmatter;
use rmcp::model::SkillResources;

const URI: &str = "skill://docs/pdf/SKILL.md";

fn skill() -> Skill {
    Skill::new(
        URI,
        SkillFrontmatter::new("pdf", "Read PDFs"),
        SkillResources::Dynamic,
    )
}

#[test]
fn ag_skills_require_both_resources_and_the_extension() -> Result<()> {
    let mut caps = json!({"prompts": {}, "extensions": {(SKILLS_EXTENSION_ID): {}}});
    assert_eq!(list_methods(&caps).collect::<Vec<_>>(), ["prompts/list"]);
    assert!(resolve("docs", &caps, "pdf", Some(URI), HashMap::new()).is_err());
    caps["resources"] = json!({});
    assert_eq!(
        list_methods(&caps).collect::<Vec<_>>(),
        ["prompts/list", "skills/list"]
    );
    let invocation = resolve("docs", &caps, "pdf", Some(URI), HashMap::new())?;
    assert!(matches!(invocation, Invocation::Skill(URI)));
    Ok(())
}

#[test]
fn ag_prompt_metadata_keeps_required_arguments_and_next_cursor() -> Result<()> {
    let prompt = Prompt::new(
        "review",
        Some("Review a change"),
        Some(vec![
            PromptArgument::new("pr").with_required(true),
            PromptArgument::new("note"),
        ]),
    );
    let mut page = ListPromptsResult::with_all_items(vec![prompt]);
    page.next_cursor = Some("next".into());
    let (entries, cursor) = entries(
        "docs",
        "prompts/list",
        ServerResult::ListPromptsResult(page),
    )?;
    assert_eq!(cursor.as_deref(), Some("next"));
    assert_eq!(
        entries[0]["arguments"],
        json!([
            {"name":"pr","required":true}, {"name":"note","required":false}
        ])
    );
    let args = HashMap::from([("pr".to_string(), "42".to_string())]);
    let Invocation::Prompt(params) =
        resolve("docs", &json!({"prompts": {}}), "review", None, args)?
    else {
        panic!("expected a prompt request");
    };
    assert_eq!(params, json!({"name":"review", "arguments":{"pr":"42"}}));
    Ok(())
}

#[test]
fn ag_prompt_text_preserves_message_order_and_rejects_blank_instructions() -> Result<()> {
    let result = ServerResult::GetPromptResult(GetPromptResult::new(vec![
        PromptMessage::new_text(Role::Assistant, "Guide"),
        PromptMessage::new_text(Role::User, "Task"),
    ]));
    assert_eq!(prompt_text(result)?, "Guide\n\nTask");
    let blank = GetPromptResult::new(vec![PromptMessage::new_text(Role::User, " ")]);
    assert!(prompt_text(ServerResult::GetPromptResult(blank)).is_err());
    Ok(())
}

#[test]
fn ag_skills_hide_non_invocable_entries_and_recheck_the_selected_skill() -> Result<()> {
    let mut hidden = skill();
    hidden.frontmatter = hidden.frontmatter.with_field("user-invocable", false);
    let page = ListSkillsResult::with_all_items(vec![hidden.clone(), skill()]);
    let (commands, _) = entries("docs", "skills/list", ServerResult::ListSkillsResult(page))?;
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["skillUri"], URI);
    let fetched = |skill| ServerResult::GetSkillResult(GetSkillResult::new(skill));
    assert!(skills::selected(fetched(hidden), URI, "pdf").is_err());
    assert!(skills::selected(fetched(skill()), URI, "other").is_err());
    let selected = skills::selected(fetched(skill()), URI, "pdf")?;
    skills::verify_frontmatter(
        &selected,
        "---\r\nname: pdf\r\ndescription: Read PDFs\r\n---\r\nRead",
    )?;
    assert!(
        skills::verify_frontmatter(&selected, "---\nname: pdf\ndescription: Changed\n---\nRead")
            .is_err()
    );
    Ok(())
}
