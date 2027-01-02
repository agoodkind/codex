//! [ag] Recreate controls at logical line boundaries when the terminal resizes.
use super::*;
use crate::pets::ImageProtocol;
use crate::transcript_image::PreviewKind;
use crate::transcript_image::TranscriptImage;
use crate::transcript_view::image_requests::Request;
use crate::transcript_view::image_requests::Source;
use crate::transcript_view::image_requests::TranscriptImages;

#[derive(Default)]
pub(in crate::transcript_view) struct ToolBody {
    pub(in crate::transcript_view) summary: Option<Arc<super::super::turn_details::brief::Brief>>,
    logical: Vec<LogicalLine>,
    rows: Vec<ToolRow>,
}

#[derive(Clone)]
pub(super) struct ToolRow {
    before: usize,
    relative: usize,
    content: Content,
}

#[derive(Clone)]
enum Content {
    Control {
        id: String,
        label: HyperlinkLine,
    },
    Image {
        data: Arc<str>,
        request: Option<Box<Request>>,
        preview: Option<Arc<TranscriptImage>>,
    },
}

impl ToolBody {
    pub(in crate::transcript_view) fn append(
        &mut self,
        lines: Vec<HyperlinkLine>,
        bidi_layout: bool,
    ) {
        self.logical
            .extend(logical_lines(&bidi::session_lines(lines, bidi_layout)));
    }

    fn push(&mut self, content: Content) {
        self.rows.push(ToolRow {
            before: self.logical.len(),
            relative: 0,
            content,
        });
    }

    pub(in crate::transcript_view) fn control(&mut self, id: String, label: HyperlinkLine) {
        self.push(Content::Control { id, label });
    }

    pub(in crate::transcript_view) fn image(&mut self, data: Arc<str>) {
        self.push(Content::Image {
            data,
            request: None,
            preview: None,
        });
    }

    pub(in crate::transcript_view) fn layout(
        mut self,
        depth: detail::Detail,
        auxiliary: Vec<HyperlinkLine>,
        width: u16,
        first: Option<(String, HyperlinkLine)>,
        header: HyperlinkLine,
        outcomes: bool,
    ) -> TextLayout {
        let block = detail::Block {
            depth,
            lines: self.logical.len(),
        };
        self.logical.extend(logical_lines(&auxiliary));
        let mut layout = TextLayout::from_logical(self.logical, width, block);
        layout.first_command = first;
        layout = if let Some(summary) = self.summary {
            layout.with_command_summary(summary, true)
        } else {
            layout.with_group_header(header, outcomes)
        };
        layout.tools = self.rows;
        layout.place_tool_rows();
        layout
    }
}

pub(super) fn command_line(label: &HyperlinkLine, prefix: String, width: u16) -> HyperlinkLine {
    let indent = prefix.chars().count();
    let mut line = label.line.clone();
    line.spans.insert(0, prefix.into());
    let clipped = line.width() > usize::from(width);
    let mut out = HyperlinkLine::new(truncate_line_with_ellipsis_if_overflow(
        line,
        usize::from(width),
    ));
    let visible = out.width().saturating_sub(indent + usize::from(clipped));
    out.hyperlinks = crate::terminal_hyperlinks::project_hyperlink_columns(
        &label.hyperlinks,
        0..visible,
        indent,
    );
    out
}

impl TextLayout {
    pub(super) fn place_tool_rows(&mut self) {
        if self.tools.is_empty() {
            return;
        }
        let mut tools = std::mem::take(&mut self.tools);
        let header = self.disclosure_row().unwrap_or_default();
        let mut row = header
            + self.disclosure_control.as_ref().map_or(1, |c| c.height)
            + usize::from(self.first_command.is_some());
        let mut offset = 0;
        let mut prev = 0;
        for tool in &mut tools {
            for line in &self.logical[prev..tool.before] {
                offset += line.origin.range.len() + 1;
            }
            prev = tool.before;
            while row < self.rows.len() && self.rows[row].source.start < offset {
                row += 1;
            }
            let pos = offset.min(self.text.len());
            tool.relative = row - header;
            match &tool.content {
                Content::Control { id, label } => {
                    let indent = if id.starts_with("input:") {
                        usize::from(self.width - self.image_width())
                    } else {
                        detail::Detail::Nested.bar_column(self.width)
                    };
                    let prefix = if id.starts_with("input:") && indent >= 2 {
                        format!("{}│ ", " ".repeat(indent - 2))
                    } else {
                        " ".repeat(indent)
                    };
                    let line = command_line(label, prefix, self.width);
                    self.insert_presentation_row(row, pos, indent, line);
                    row += 1;
                }
                Content::Image {
                    preview: Some(image),
                    request,
                    ..
                } if image.columns <= self.image_width() => {
                    let indent = self.width - self.image_width();
                    for _ in 0..image.rows_with_controls(
                        request.as_ref().is_some_and(|r| r.tile.is_some()),
                        self.width,
                    ) {
                        self.insert_presentation_row(row, pos, 0, Line::default());
                        self.rows[row].detail_inset = indent;
                        row += 1;
                    }
                }
                Content::Image { .. } => {}
            }
        }
        self.tools = tools;
    }

    pub(in crate::transcript_view) fn tool_controls(
        &self,
    ) -> impl DoubleEndedIterator<Item = (usize, &String)> {
        let header = self.disclosure_row().unwrap_or_default();
        self.first_command
            .iter()
            .map(move |(id, _)| {
                (
                    header + self.disclosure_control.as_ref().map_or(1, |c| c.height),
                    id,
                )
            })
            .chain(
                self.tools
                    .iter()
                    .filter_map(move |tool| match &tool.content {
                        Content::Control { id, .. } => Some((header + tool.relative, id)),
                        _ => None,
                    }),
            )
    }

    pub(in crate::transcript_view) fn tool_control(&self, row: usize) -> Option<&String> {
        self.tool_controls()
            .find(|(at, _)| *at == row)
            .map(|(_, id)| id)
    }

    pub(in crate::transcript_view) fn refresh_live_images(
        &self,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
        cache: &mut TranscriptImages,
    ) -> Option<Arc<Self>> {
        let needs_update = self.tools.iter().enumerate().any(|(slot, tool)| {
            let Content::Image {
                request, preview, ..
            } = &tool.content
            else {
                return false;
            };
            request.as_ref().is_none_or(|req| {
                let mut updated = req.as_ref().clone();
                let columns = cache.size_preview(&mut updated, slot, self.image_width());
                req.protocol != protocol
                    || req.cell_size != cell_size
                    || req.tile != updated.tile
                    || (preview.is_none() && cache.fitted(req, columns).is_some())
            })
        });
        if !needs_update {
            return None;
        }
        let mut layout = self.rewrap(self.width);
        layout.attach_tool_images(None, protocol, cell_size, cache);
        Some(Arc::new(layout))
    }

    pub(in crate::transcript_view) fn attach_tool_images(
        &mut self,
        cell: Option<&Arc<dyn crate::history_cell::HistoryCell>>,
        protocol: ImageProtocol,
        cell_size: Option<(u32, u32)>,
        cache: &mut TranscriptImages,
    ) {
        let columns = self.image_width();
        let mut changed = false;
        for (slot, tool) in self.tools.iter_mut().enumerate() {
            let Content::Image {
                data,
                request,
                preview,
            } = &mut tool.content
            else {
                continue;
            };
            let mut req = Request {
                tile: None,
                reply: cell.map(Arc::downgrade),
                source: Source::Data(Arc::downgrade(data)),
                columns,
                kind: PreviewKind::Inline,
                protocol,
                cell_size,
            };
            changed |= preview.is_some();
            let width = cache.size_preview(&mut req, slot, columns);
            *preview = cache.fitted(&req, width);
            changed |= preview.is_some();
            *request = Some(Box::new(req));
            self.has_markdown_images = true;
        }
        if changed {
            *self = self.rewrap(self.width);
        }
    }

    pub(super) fn tool_requests(&self, rows: Range<usize>) -> impl Iterator<Item = &Request> {
        let header = self.disclosure_row().unwrap_or_default();
        self.tools
            .iter()
            .filter_map(move |tool| match &tool.content {
                Content::Image { request, .. }
                    if rows.contains(&(header + tool.relative).saturating_sub(1)) =>
                {
                    request.as_deref()
                }
                _ => None,
            })
    }

    pub(super) fn tool_regions(
        &self,
    ) -> impl Iterator<Item = (usize, u16, &Arc<TranscriptImage>, &Request)> {
        let header = self.disclosure_row().unwrap_or_default();
        self.tools
            .iter()
            .filter_map(move |tool| match &tool.content {
                Content::Image {
                    preview: Some(image),
                    request: Some(request),
                    ..
                } if image.columns <= self.image_width() => Some((
                    header + tool.relative,
                    self.width - self.image_width(),
                    image,
                    request.as_ref(),
                )),
                _ => None,
            })
    }
}
