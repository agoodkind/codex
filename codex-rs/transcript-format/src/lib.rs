//! [ag] Format transcript content without owning the terminal or chat state.
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;

pub mod disclosure;
mod reasoning;
pub mod tools;
pub use reasoning::Summary;

#[cfg(test)]
mod tests;

pub fn disclosure_indent(width: u16) -> u16 {
    (width / 4).min(4)
}

pub fn style_blocked_hook(line: &mut Line<'_>) {
    // Hook output can specify its own foreground color on individual spans.
    for span in &mut line.spans {
        span.style = span.style.fg(Color::Red);
    }
}

pub fn reaction_edge(emoji: &'static str, prompt: Style, width: u16) -> Option<Line<'static>> {
    let glyph = Span::styled(emoji, prompt);
    // Reserve two corners and one column between the badge and the right edge.
    let left = usize::from(width).checked_sub(glyph.width() + 3)?;
    let (before, after, edge) = match prompt.bg {
        None | Some(Color::Reset) => (" ".repeat(left + 1), "  ", Style::reset()),
        // Both corners fill the upper half and extend toward the emoji below it.
        Some(fill) => (
            format!("{}▜", "▀".repeat(left)),
            "▛▀",
            Style::reset().fg(fill),
        ),
    };
    Some(Line::from(vec![
        Span::styled(before, edge),
        glyph,
        Span::styled(after, edge),
    ]))
}

pub fn update_notice(version: Option<&str>, elapsed_ms: Option<u64>) -> Line<'static> {
    let mut text = "✓ Codex updated".to_owned();
    if let Some(version) = version {
        text.push_str(&format!(" to version {version}"));
    }
    if let Some(elapsed_ms) = elapsed_ms {
        let minutes = elapsed_ms / 60_000;
        let seconds = elapsed_ms / 1_000 % 60;
        let mut parts = Vec::new();
        for (count, unit) in [(minutes, "minute"), (seconds, "second")] {
            if count == 1 {
                parts.push(format!("1 {unit}"));
            } else if count > 1 {
                parts.push(format!("{count} {unit}s"));
            }
        }
        let duration = if parts.is_empty() {
            "less than a second".to_owned()
        } else {
            parts.join(" ")
        };
        text.push_str(&format!(" (took {duration})"));
    }
    text.push('.');
    Line::from(text).style(Color::Green)
}
