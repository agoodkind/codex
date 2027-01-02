//! [ag] Render agent identities without changing the addresses used by tools.
use super::*;

pub(crate) fn job(path: &str) -> String {
    let leaf = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    if path == "/root" {
        return "Main".into();
    }
    let mut words = Vec::new();
    for word in leaf.split('_').filter(|word| !word.is_empty()) {
        const ACRONYMS: [&str; 10] = [
            "ui", "ux", "api", "cli", "ci", "sql", "css", "html", "http", "tui",
        ];
        if ACRONYMS.contains(&word) {
            words.push(word.to_ascii_uppercase());
            continue;
        }
        if let Some((prefix, role)) = ACRONYMS.iter().find_map(|prefix| {
            let role = word.strip_prefix(prefix)?;
            matches!(role, "planner" | "reviewer" | "designer" | "tester").then_some((prefix, role))
        }) {
            words.push(prefix.to_ascii_uppercase());
            words.push(role.to_owned());
            continue;
        }
        let mut text = word.to_owned();
        if words.is_empty()
            && let Some(first) = text.get_mut(..1)
        {
            first.make_ascii_uppercase();
        }
        words.push(text);
    }
    if words.is_empty() {
        return "Agent".into();
    }
    words.join(" ")
}

pub(crate) fn label(nickname: Option<&str>, path: &str) -> String {
    let task = job(path);
    match nickname.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if name.eq_ignore_ascii_case(&task) => name.to_owned(),
        Some(name) => format!("{name} ({task})"),
        None => task,
    }
}

pub(crate) fn styled(id: ThreadId, label: String) -> Line<'static> {
    let split = label
        .find(" (")
        .or_else(|| label.find(" ["))
        .unwrap_or(label.len());
    let mut line = Line::from(
        label[..split]
            .to_owned()
            .bold()
            .fg(crate::thread_color::thread_color(id)),
    );
    if split < label.len() {
        line.push_span(label[split..].to_owned().dim());
    }
    line
}

pub(crate) fn action(
    kind: &SubAgentActivityKind,
    message: Option<&codex_protocol::items::SubAgentActivityMessage>,
) -> &'static str {
    if matches!(
        (kind, message),
        (
            SubAgentActivityKind::Interacted,
            Some(codex_protocol::items::SubAgentActivityMessage::Received(_))
        )
    ) {
        return "Received message from";
    }
    match kind {
        SubAgentActivityKind::Started => "Spawned",
        SubAgentActivityKind::Interacted => "Sent message to",
        SubAgentActivityKind::Interrupted => "Interrupted",
        SubAgentActivityKind::Completed => "Completed",
    }
}

pub(super) fn activity(
    item: &ThreadItemPayload,
    metadata: impl Fn(ThreadId) -> AgentMetadata,
) -> Option<(HyperlinkLine, Option<ThreadId>)> {
    let ThreadItemPayload::SubAgentActivity {
        kind,
        agent_path,
        agent_thread_id,
        model,
        message,
        ..
    } = item
    else {
        return None;
    };
    let action = action(kind, message.as_ref());
    let id = parse_thread_id(agent_thread_id);
    let agent = id.map(metadata).unwrap_or_default();
    let missing = id.filter(|_| agent.nickname().is_none());
    let name = label(agent.nickname(), agent_path);
    let title = chat_heading(id, action, name, model.as_deref(), true);
    Some((title, missing))
}

pub(crate) fn chat_heading(
    id: Option<ThreadId>,
    action: &str,
    peer: String,
    model: Option<&str>,
    link: bool,
) -> HyperlinkLine {
    let mut title = title_text(format!("{action} "));
    if let Some(id) = id {
        let start = title.width();
        let mut label = styled(id, peer);
        if !link && let Some(relation) = label.spans.get_mut(1) {
            *relation = relation.clone().not_dim();
        }
        title.line.spans.extend(label.spans);
        if link {
            title
                .hyperlinks
                .push(TerminalHyperlink::agent(start..title.width(), id));
        }
    } else {
        title.line.push_span(peer);
    }
    if let Some(name) = model.map(str::trim).filter(|s| !s.is_empty()) {
        title
            .line
            .push_span(format!(" [{name}]").dim().italic().not_bold());
    }
    title
}

pub(crate) fn model_footer(
    model: Option<String>,
    width: u16,
    use_theme_colors: bool,
) -> Line<'static> {
    let Some(model) = model else {
        return Line::default();
    };
    let line = crate::bottom_pane::status_line_from_segments(
        [(crate::bottom_pane::StatusLineItem::ModelName, model)],
        use_theme_colors,
        /*thread_id*/ None,
        /*pull_request_url*/ None,
    );
    crate::line_truncation::truncate_line_with_ellipsis_if_overflow(
        line.map(|segment| segment.line).unwrap_or_default(),
        usize::from(width),
    )
}

#[cfg(test)]
mod tests;
