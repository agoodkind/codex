//! [ag] Keep each team and its roster together as one selectable item.
use super::*;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::width::display_width;

type Headings = (&'static str, &'static str, &'static str);

pub(crate) struct Group {
    pub section: Option<String>,
    pub details: Vec<(String, String, String)>,
}

pub(crate) struct Tables {
    main: Columns,
    search: Option<Columns>,
}

#[derive(Clone, Copy)]
pub(super) struct Columns {
    headings: Option<Headings>,
    gutter: usize,
    label: usize,
    value: usize,
}

pub(crate) fn delegation_columns(
    mut params: SelectionViewParams,
    headings: Option<Headings>,
) -> SelectionViewParams {
    let gutter = if params.auto_number_shortcuts && !params.is_searchable {
        5
    } else {
        2
    };
    params.delegation_columns = Some(Box::new(Tables {
        main: Columns::measure(&params.items, headings, gutter),
        search: (!params.search_items.is_empty()).then(|| {
            Columns::measure(
                &params.search_items,
                Some(codex_settings::subagent::MODEL_COLUMNS),
                gutter,
            )
        }),
    }));
    params.row_display = SelectionRowDisplay::Wrapped;
    params.max_visible_rows = params.max_visible_rows.max(12);
    params
}

impl Columns {
    fn measure(items: &[SelectionItem], headings: Option<Headings>, gutter: usize) -> Self {
        let mut columns = Columns {
            headings,
            gutter,
            label: headings.map_or(0, |h| display_width(h.0)),
            value: headings.map_or(0, |h| display_width(h.1)),
        };
        for item in items {
            if let Some(group) = &item.delegation_group {
                for (label, value, _) in &group.details {
                    columns.label = columns.label.max(display_width(label) + 2);
                    columns.value = columns.value.max(display_width(value));
                }
                if !group.details.is_empty() {
                    continue;
                }
            }
            let marker = if item.is_current { " (current)" } else { "" };
            columns.label = columns.label.max(display_width(&item.name) + marker.len());
            if let Some(value) = &item.category_tag {
                columns.value = columns.value.max(display_width(value));
            }
        }
        columns
    }
    fn layout(self, width: usize) -> LayoutWidths {
        // Reserve the prompt gutter and a two-cell gap between adjacent columns.
        let available = width.saturating_sub(self.gutter + 2);
        let label = self.label.min(available / 2).max(1);
        let value = self.value.min(available.saturating_sub(label + 2)).max(1);
        let remaining = available.saturating_sub(label + value + 4);
        let help = (width >= 78 && remaining >= 24).then_some(remaining);
        LayoutWidths { label, value, help }
    }

    pub(super) fn render_headings(self, area: Rect, buf: &mut Buffer) {
        let Some((name, value, help)) = self.headings else {
            return;
        };
        let layout = self.layout(usize::from(area.width) + 4);
        if area.is_empty()
            || display_width(name) > layout.label
            || display_width(value) > layout.value
        {
            return;
        }
        let mut line = Line::from(" ".repeat(self.gutter.saturating_sub(2)));
        line.push_span(name.bold());
        line.push_span(" ".repeat((layout.label + 2).saturating_sub(display_width(name))));
        line.push_span(value.bold());
        if layout
            .help
            .is_some_and(|width| display_width(help) <= width)
        {
            line.push_span(" ".repeat((layout.value + 2).saturating_sub(display_width(value))));
            line.push_span(help.bold());
        }
        Widget::render(line, area, buf);
    }
}

struct LayoutWidths {
    label: usize,
    value: usize,
    help: Option<usize>,
}

impl LayoutWidths {
    fn row(
        &self,
        prefix: Line<'static>,
        label: &str,
        value: &str,
        help: &str,
    ) -> Vec<HyperlinkLine> {
        let indent = prefix.width();
        let mut lines = vec![prefix];
        let mut append = |text: &str, column: usize, width: usize, secondary: bool| {
            if text.is_empty() {
                return;
            }
            let wrapped = word_wrap_lines([Line::from(text)], width);
            for (index, cell) in wrapped.into_iter().enumerate() {
                if index == lines.len() {
                    lines.push(Line::default());
                }
                let line = &mut lines[index];
                line.push_span(" ".repeat(column.saturating_sub(line.width())));
                for span in cell.spans {
                    line.push_span(if secondary { span.dim() } else { span });
                }
            }
        };
        append(label, indent, self.label, false);
        append(value, indent + self.label + 2, self.value, true);
        if let Some(width) = self.help {
            append(help, indent + self.label + self.value + 4, width, true);
        }
        lines.into_iter().map(HyperlinkLine::from).collect()
    }
}

impl ListSelectionView {
    pub(super) fn active_columns(&self) -> Option<Columns> {
        let tables = self.delegation_columns.as_ref()?;
        if self.search_items_active() {
            tables.search
        } else {
            Some(tables.main)
        }
    }

    pub(super) fn rows_at_width(&self, width: u16) -> Vec<GenericDisplayRow> {
        let mut rows = self.build_rows();
        let Some(columns) = self.active_columns() else {
            return rows;
        };
        let layout = columns.layout(usize::from(width));
        for (row, &index) in rows.iter_mut().zip(&self.filtered_indices) {
            let item = &self.active_items()[index];
            let group = item.delegation_group.as_deref();
            let prefix = Line::from(row.name_prefix_spans.clone());
            if let Some(section) = group.and_then(|group| group.section.as_ref()) {
                let line = Line::from(vec![
                    " ".repeat(columns.gutter).into(),
                    section.clone().bold(),
                ]);
                row.wrapped_name.push(line.into());
            }
            if let Some(group) = group.filter(|group| !group.details.is_empty()) {
                let mut heading = prefix;
                heading.push_span(row.name.clone().bold());
                row.wrapped_name.extend(
                    word_wrap_lines([heading], width.max(1) as usize)
                        .into_iter()
                        .map(HyperlinkLine::from),
                );
                for (role, target, help) in &group.details {
                    let label = format!("  {role}");
                    row.wrapped_name.extend(layout.row(
                        Line::from(" ".repeat(columns.gutter)),
                        &label,
                        target,
                        help,
                    ));
                }
            } else {
                let help = row.disabled_reason.as_ref().or(row.description.as_ref());
                row.wrapped_name.extend(layout.row(
                    prefix,
                    &row.name,
                    row.category_tag.as_deref().unwrap_or_default(),
                    help.map_or("", String::as_str),
                ));
                if layout.help.is_none()
                    && row.is_disabled
                    && let Some(reason) = help
                {
                    row.wrapped_name.extend(
                        word_wrap_lines(
                            [Line::from(reason.clone()).dim()],
                            usize::from(width.max(1)),
                        )
                        .into_iter()
                        .map(HyperlinkLine::from),
                    );
                }
            }
        }
        rows
    }

    pub(super) fn delegation_notes(&self, columns: Columns, width: u16) -> Vec<Line<'static>> {
        let layout = columns.layout(usize::from(width) + 2);
        let mut lines = Vec::new();
        if let Some(item) = self
            .selected_actual_idx()
            .and_then(|index| self.active_items().get(index))
        {
            if layout.help.is_none() && !item.is_disabled && item.disabled_reason.is_none() {
                if let Some(help) = &item.description {
                    lines.push(Line::from(help.clone()).dim());
                }
                if let Some(group) = &item.delegation_group {
                    for (role, _, help) in &group.details {
                        lines.push(Line::from(format!("{role}: {help}")).dim());
                    }
                }
            }
            if let Some(note) = &item.selected_note {
                lines.push(Line::from(note.clone()).dim());
            }
        }
        if let Some(note) = &self.footer_note {
            lines.push(note.clone().dim());
        }
        word_wrap_lines(lines, usize::from(width.max(1)))
    }
}
