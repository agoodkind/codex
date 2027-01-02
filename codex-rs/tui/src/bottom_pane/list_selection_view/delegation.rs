//! [ag] Keep each team and its roster together as one selectable item.
use super::*;
use crate::bottom_pane::picker_style::ForkPickerStyles;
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
    params.fork_style = true;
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
            let marker = if item.is_current {
                " ✓ (current)"
            } else {
                ""
            };
            columns.label = columns
                .label
                .max(display_width(&item.name) + display_width(marker));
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

    pub(super) fn render_headings(self, area: Rect, buf: &mut Buffer, styles: ForkPickerStyles) {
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
        line.push_span(Span::styled(name, styles.heading()));
        line.push_span(" ".repeat((layout.label + 2).saturating_sub(display_width(name))));
        line.push_span(Span::styled(value, styles.heading()));
        if layout
            .help
            .is_some_and(|width| display_width(help) <= width)
        {
            line.push_span(" ".repeat((layout.value + 2).saturating_sub(display_width(value))));
            line.push_span(Span::styled(help, styles.heading()));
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
        label: Vec<Span<'static>>,
        value: Vec<Span<'static>>,
        help: Span<'static>,
    ) -> Vec<HyperlinkLine> {
        let indent = prefix.width();
        let mut lines = vec![prefix];
        let mut append = |cell: Line<'static>, column: usize, width: usize| {
            if cell.width() == 0 {
                return;
            }
            let wrapped = word_wrap_lines([cell], width);
            for (index, cell) in wrapped.into_iter().enumerate() {
                if index == lines.len() {
                    lines.push(Line::default());
                }
                let line = &mut lines[index];
                line.push_span(" ".repeat(column.saturating_sub(line.width())));
                line.spans.extend(cell.spans);
            }
        };
        append(label.into(), indent, self.label);
        append(value.into(), indent + self.label + 2, self.value);
        if let Some(width) = self.help {
            append(help.into(), indent + self.label + self.value + 4, width);
        }
        lines.into_iter().map(HyperlinkLine::from).collect()
    }
}

fn label_spans(
    item: &SelectionItem,
    style: ratatui::style::Style,
    styles: ForkPickerStyles,
) -> Vec<Span<'static>> {
    let mut spans = if let Some(name) = item.name.strip_suffix(" (Global Default)") {
        vec![
            Span::styled(name.to_owned(), style),
            Span::styled(" (Global Default)", styles.secondary),
        ]
    } else {
        vec![Span::styled(item.name.clone(), style)]
    };
    if item.is_current {
        spans.push(Span::styled(" ✓", styles.value));
        spans.push(Span::styled(" (current)", styles.secondary));
    }
    spans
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
        let fork_style = self.has_fork_style();
        if self.fork_picker.is_none() {
            return rows;
        }
        let columns = self.active_columns();
        let layout = columns.map(|columns| columns.layout(usize::from(width)));
        let width = usize::from(width.max(1));
        let background = self.fork_background();
        for (visible_index, (row, &index)) in
            rows.iter_mut().zip(&self.filtered_indices).enumerate()
        {
            let item = &self.active_items()[index];
            if !fork_style && !row.is_back {
                continue;
            }
            let group = item.delegation_group.as_deref();
            let focus = (self.state.selected_idx == Some(visible_index) && !row.is_disabled)
                .then_some(row.selection_style)
                .flatten();
            let styles = ForkPickerStyles::new(background, focus);
            let mut prefix = Line::from(row.name_prefix_spans.clone());
            let label = if row.is_disabled || row.is_back {
                styles.secondary
            } else {
                styles.label
            };
            let help = row.disabled_reason.as_ref().or(row.description.as_ref());
            let help = Span::styled(help.cloned().unwrap_or_default(), styles.secondary);
            let value = row.category_tag.as_deref().unwrap_or_default();
            let Some((columns, layout)) = columns.zip(layout.as_ref()) else {
                prefix.spans.extend(label_spans(item, label, styles));
                if !value.is_empty() {
                    prefix.push_span("  ");
                    prefix.spans.extend(styles.value_spans(value));
                }
                if help.width() > 0 {
                    prefix.push_span("  ");
                    prefix.push_span(help);
                }
                row.wrapped_name = word_wrap_lines([prefix], width)
                    .into_iter()
                    .map(HyperlinkLine::from)
                    .collect();
                continue;
            };
            if let Some(section) = group.and_then(|group| group.section.as_ref()) {
                let line = Line::from(vec![
                    " ".repeat(columns.gutter).into(),
                    Span::styled(section.clone(), styles.heading()),
                ]);
                row.wrapped_name.push(line.into());
            }
            if let Some(group) = group.filter(|group| !group.details.is_empty()) {
                prefix.spans.extend(label_spans(item, label.bold(), styles));
                row.wrapped_name.extend(
                    word_wrap_lines([prefix], width)
                        .into_iter()
                        .map(HyperlinkLine::from),
                );
                for (role, target, help) in &group.details {
                    let label = format!("  {role}");
                    row.wrapped_name.extend(layout.row(
                        Line::from(" ".repeat(columns.gutter)),
                        vec![Span::styled(label, styles.label)],
                        styles.value_spans(target),
                        Span::styled(help.clone(), styles.secondary),
                    ));
                }
            } else {
                row.wrapped_name.extend(layout.row(
                    prefix,
                    label_spans(item, label, styles),
                    styles.value_spans(value),
                    help.clone(),
                ));
                if layout.help.is_none() && row.is_disabled && help.width() > 0 {
                    row.wrapped_name.extend(
                        word_wrap_lines([Line::from(help)], width)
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
        let styles = ForkPickerStyles::new(/*background*/ None, /*focus*/ None);
        let mut lines = Vec::new();
        if let Some(item) = self
            .selected_actual_idx()
            .and_then(|index| self.active_items().get(index))
        {
            if layout.help.is_none() && !item.is_disabled && item.disabled_reason.is_none() {
                if let Some(help) = &item.description {
                    lines.push(Line::styled(help.clone(), styles.secondary));
                }
                if let Some(group) = &item.delegation_group {
                    for (role, _, help) in &group.details {
                        lines.push(Line::from(vec![
                            Span::styled(format!("{role}: "), styles.heading()),
                            Span::styled(help.clone(), styles.secondary),
                        ]));
                    }
                }
            }
            if let Some(note) = &item.selected_note {
                lines.push(Line::styled(note.clone(), styles.secondary));
            }
        }
        if let Some(note) = &self.footer_note {
            lines.push(note.clone().patch_style(styles.secondary));
        }
        word_wrap_lines(lines, usize::from(width.max(1)))
    }
}
