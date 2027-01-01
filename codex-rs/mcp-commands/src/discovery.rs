use super::*;

pub(super) fn supports_skills(capabilities: &Value) -> bool {
    capabilities["resources"].is_object()
        && capabilities["extensions"][SKILLS_EXTENSION_ID].is_object()
}

pub fn list_methods(capabilities: &Value) -> impl Iterator<Item = &'static str> {
    [
        (capabilities["prompts"].is_object(), "prompts/list"),
        (supports_skills(capabilities), "skills/list"),
    ]
    .into_iter()
    .filter_map(|(enabled, method)| enabled.then_some(method))
}

pub fn sort_entries(entries: &mut [Value]) {
    fn key(v: &Value) -> (Option<&str>, Option<&str>, Option<&str>) {
        (
            v["server"].as_str(),
            v["name"].as_str(),
            v["skillUri"].as_str(),
        )
    }
    entries.sort_by(|a, b| key(a).cmp(&key(b)));
}

pub fn entries(
    server: &str,
    method: &str,
    result: ServerResult,
) -> Result<(Vec<Value>, Option<String>)> {
    match result {
        ServerResult::ListPromptsResult(result) if method == "prompts/list" => Ok((
            result
                .prompts
                .into_iter()
                .map(|p| prompt_entry(server, p))
                .collect(),
            result.next_cursor,
        )),
        ServerResult::ListSkillsResult(result) if method == "skills/list" => {
            skills::entries(server, result)
        }
        _ => bail!("{method} returned an unexpected response"),
    }
}

fn prompt_entry(server: &str, prompt: Prompt) -> Value {
    let arguments: Vec<_> = prompt
        .arguments
        .into_iter()
        .flatten()
        .map(|arg| json!({"name":arg.name, "required":arg.required == Some(true)}))
        .collect();
    json!({
        "server": server, "name": prompt.name, "description": prompt.description,
        "skillUri": null, "arguments": arguments
    })
}
