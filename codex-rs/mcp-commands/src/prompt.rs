use super::*;

pub fn prompt_text(result: ServerResult) -> Result<String> {
    let ServerResult::GetPromptResult(prompt) = result else {
        bail!("prompts/get returned an unexpected response");
    };
    let mut messages = Vec::new();
    for message in prompt.messages {
        let text = match message.content {
            ContentBlock::Text(content) => content.text,
            ContentBlock::Resource(resource) => match resource.resource {
                ResourceContents::TextResourceContents { text, .. } => text,
                _ => bail!("The prompt contains a binary resource"),
            },
            ContentBlock::ResourceLink(resource) => resource.uri,
            _ => bail!("The prompt contains unsupported non-text content"),
        };
        messages.push(text);
    }
    let text = messages.join("\n\n");
    ensure!(
        !text.trim().is_empty(),
        "The MCP prompt returned empty instructions"
    );
    Ok(text)
}

#[cfg(test)]
mod tests;
