use super::*;

pub(super) fn python(tool: &'static str, output: &str) -> Option<Outcome> {
    let mut summaries = output.lines().filter_map(|line| {
        let text = if tool == "basedpyright" {
            line
        } else {
            line.strip_prefix("Found ")?
        };
        let (n, tail) = text.split_once(' ')?;
        if !matches!(
            tail.split_whitespace().next()?.trim_end_matches([',', '.']),
            "error" | "errors"
        ) {
            return None;
        }
        let errors = n.parse::<u64>().ok().filter(|n| *n > 0)?;
        let remaining = tail.split_once(" fixed, ").and_then(|(_, s)| count(s));
        Some((errors, remaining))
    });
    let (errors, remaining) = summaries.next()?;
    if summaries.next().is_some() {
        return None;
    }
    let mut result = status(tool)
        .text("found ")
        .name(&errors.to_string())
        .text(if errors == 1 { " error" } else { " errors" });
    if let Some(left) = remaining {
        result = result
            .text(" (")
            .name(&left.to_string())
            .text(" remaining)");
    }
    Some(result)
}
