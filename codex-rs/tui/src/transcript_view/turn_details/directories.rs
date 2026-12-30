//! [ag] Abbreviate directory labels without changing the paths used for navigation.
use super::Entry;
use super::TurnRow;
use crate::markdown_render::FileLink;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::terminal_hyperlinks::TerminalHyperlink;
use crate::transcript_view::command_results::Part;
use ratatui::style::Stylize;
use ratatui::text::Span;
use std::sync::Arc;

pub(super) fn distinguish(rows: &mut [Entry]) {
    let mut directories = Vec::new();
    for row in rows {
        let Some(TurnRow::Tools(group)) = &mut row.row else {
            continue;
        };
        for result in Arc::make_mut(group).summary.outcomes.iter_mut().flatten() {
            let branch = result.parts.windows(2).find_map(|parts| match parts {
                [Part::Text(" for branch "), Part::Name(name)] => Some(name.clone()),
                _ => None,
            });
            for part in &mut result.parts {
                if let Part::Directory(path, label) = part {
                    directories.push((path.as_str(), branch.clone(), label));
                }
            }
        }
    }
    let paths: Vec<_> = directories
        .iter()
        .map(|(path, branch, _)| (*path, branch.clone()))
        .collect();
    for (path, branch, label) in directories {
        let trimmed = path.trim_end_matches(['/', '\\']);
        for (offset, _) in trimmed.rmatch_indices(['/', '\\']) {
            let suffix = &trimmed[offset + 1..];
            if paths.iter().any(|(other, other_branch)| {
                *other != path
                    && (branch.is_none() || other_branch.is_none() || branch == *other_branch)
                    && other
                        .trim_end_matches(['/', '\\'])
                        .strip_suffix(suffix)
                        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['/', '\\']))
            }) {
                continue;
            }
            *label = suffix.to_owned();
            break;
        }
    }
}

pub(super) fn append(line: &mut HyperlinkLine, path: &str, label: String) {
    let start = line.source_width();
    let span = Span::raw(label).bold();
    if path.contains(char::is_control) || path.contains("://") {
        line.push_span(span, None);
        return;
    }
    line.push_span(span.underlined(), None);
    let folder = if path.ends_with('/') {
        path.to_owned()
    } else {
        format!("{path}/")
    };
    line.hyperlinks.push(TerminalHyperlink::document(
        start..line.source_width(),
        FileLink {
            path: folder,
            location: None,
            environment: None,
        },
    ));
}

// Each directory occupies one span. Adjust every subsequent link after shortening a span.
pub(in crate::transcript_view) fn fit(line: &HyperlinkLine, width: usize) -> Option<HyperlinkLine> {
    let mut excess = line.width().saturating_sub(width);
    if excess == 0 || !line.hyperlinks.iter().any(TerminalHyperlink::is_document) {
        return None;
    }
    let mut result = line.clone();
    let mut offset = 0;
    let mut removed = 0;
    for span in &mut result.line.spans {
        let original = span.width();
        if let Some(link) = result
            .hyperlinks
            .iter_mut()
            .find(|link| link.columns.start == offset)
        {
            link.columns.start -= removed;
            if link.is_document() && excess > 0 && original > 8 {
                let limit = original.saturating_sub(excess).max(8);
                let label = crate::line_truncation::middle_label(&span.content, limit);
                span.content = label.into();
                let reduction = original.saturating_sub(span.width());
                excess = excess.saturating_sub(reduction);
                removed += reduction;
            }
            link.columns.end -= removed;
        }
        offset += original;
    }
    Some(result)
}
