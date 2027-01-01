//! [ag] Format transcript content without owning the terminal or chat state.
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;

pub mod disclosure;
mod hook;
mod reasoning;
pub mod tools;
pub use hook::blocked_hook_label;
pub use hook::style_blocked_hook;
pub use reasoning::Summary;

#[cfg(test)]
mod tests;

pub fn disclosure_indent(width: u16) -> u16 {
    (width / 4).min(4)
}

pub fn reaction_edge(emoji: &'static str, prompt: Style, width: u16) -> Option<Line<'static>> {
    let glyph = Span::styled(emoji, prompt);
    let left = usize::from(width).checked_sub(glyph.width() + 3)?;
    Some(
        Line::from(vec![
            Span::raw(" ".repeat(left + 1)),
            glyph,
            Span::raw("  "),
        ])
        .style(prompt),
    )
}

pub fn update_notice(version: Option<&str>, elapsed_ms: Option<u64>) -> Line<'static> {
    update_line("✓ Codex updated", version, elapsed_ms).style(Color::Green)
}

pub fn daemon_update_notice(version: Option<&str>, elapsed_ms: Option<u64>) -> Line<'static> {
    update_line("Codex daemon updated", version, elapsed_ms)
}

fn update_line(label: &str, version: Option<&str>, elapsed_ms: Option<u64>) -> Line<'static> {
    let mut text = label.to_owned();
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
    Line::from(text)
}
