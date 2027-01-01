use ratatui::style::Color;
use ratatui::text::Line;

pub fn blocked_hook_label(lines: impl Iterator<Item = String>) -> String {
    lines
        .map(|line| line.replace(char::is_control, " "))
        .find(|line| !line.trim().is_empty())
        .map_or_else(|| "Blocked by hook".into(), |line| line.trim().to_owned())
}

pub fn style_blocked_hook(line: &mut Line<'_>) {
    // Hook output can specify its own foreground color on individual spans.
    for span in &mut line.spans {
        span.style = span.style.fg(Color::Red);
    }
}
