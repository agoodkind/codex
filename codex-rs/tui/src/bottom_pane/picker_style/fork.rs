use ratatui::style::Color;
use ratatui::style::Modifier;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::text::Span;

use crate::style::accent_color_on;
use crate::style::readable_color_on;
use crate::style::secondary_text_style_on;

#[derive(Clone, Copy)]
pub(crate) struct ForkPickerStyles {
    pub label: Style,
    pub value: Style,
    pub secondary: Style,
}

impl ForkPickerStyles {
    pub(crate) fn new(background: Option<Color>, focus: Option<Style>) -> Self {
        let surface = focus.and_then(|style| style.bg).or(background);
        let foreground = focus.and_then(|style| style.fg).unwrap_or(Color::Reset);
        let reversed = focus.is_some_and(|style| style.add_modifier.contains(Modifier::REVERSED));
        let base = Style::new().not_bold().not_dim();
        let label = base.fg(readable_color_on(foreground, surface));
        let value = base
            .fg(if focus.is_some() {
                label.fg.unwrap_or(Color::Reset)
            } else {
                accent_color_on(surface)
            })
            .bold();
        let secondary = if reversed {
            base.fg(Color::Reset)
        } else {
            secondary_text_style_on(foreground, surface)
        };
        Self {
            label,
            value,
            secondary,
        }
    }

    pub(crate) fn heading(self) -> Style {
        self.secondary.bold()
    }

    pub(crate) fn placeholder(self) -> Style {
        self.secondary.italic()
    }

    pub(crate) fn search_line(
        self,
        label: &'static str,
        query: Span<'static>,
        is_placeholder: bool,
    ) -> Line<'static> {
        let text = if is_placeholder {
            self.placeholder()
        } else {
            self.label.bold()
        };
        Line::from(vec![Span::styled(label, self.secondary), query.style(text)])
    }

    pub(crate) fn hint<'a>(self, mut line: Line<'a>) -> Line<'a> {
        line.style = line.style.not_dim();
        for span in &mut line.spans {
            let role = if span.style.add_modifier.contains(Modifier::BOLD) {
                self.value
            } else {
                self.secondary
            };
            span.style = span.style.patch(role);
        }
        line
    }

    pub(crate) fn value_spans(self, value: &str) -> Vec<Span<'static>> {
        if matches!(
            value,
            "Add a Name"
                | "Choose a Model"
                | "Choose a Team"
                | "Choose a Level"
                | "Not Set"
                | "(disabled)"
        ) {
            return vec![Span::styled(value.to_owned(), self.placeholder())];
        }
        if value.contains(" / ")
            && let Some((label, detail)) = value.rsplit_once(" (")
            && detail.ends_with(')')
        {
            return vec![
                Span::styled(label.to_owned(), self.value),
                Span::styled(format!(" ({detail}"), self.secondary),
            ];
        }
        vec![Span::styled(value.to_owned(), self.value)]
    }
}
