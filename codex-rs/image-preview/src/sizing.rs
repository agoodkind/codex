//! [ag] Fit thumbnails and enlarged images within the terminal and pixel budget.
use ratatui::layout::Position;
use ratatui::layout::Rect;

pub const WIDTH: u16 = 6;
const MAX_ATTACHMENT_PIXELS: u32 = 8_000_000;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub height: u16,
    pub visible: usize,
    pub hidden: usize,
    pub columns: u16,
    pub rows: u16,
    pub start: usize,
    pub expanded: bool,
}

impl Layout {
    pub fn new(
        width: u16,
        max_height: u16,
        count: usize,
        preferred_rows: u16,
        expanded: Option<usize>,
    ) -> Self {
        if count == 0 || max_height < 2 {
            return Self::default();
        }
        if let Some(start) = expanded.filter(|&i| i < count && width >= 12 && max_height >= 4) {
            let rows = (max_height - 1).min(24);
            return Self {
                height: rows + 1,
                visible: 1,
                columns: width.min(96),
                rows,
                start,
                expanded: true,
                ..Self::default()
            };
        }
        let mut layout = Self::default();
        for rows in [9, 6, 3] {
            if rows > preferred_rows || rows >= max_height {
                continue;
            }
            let columns = 2 * rows;
            let mut visible = count.min((usize::from(width) + 1) / usize::from(columns + 1));
            while visible > 0 && visible < count {
                let badge = 2 + (count - visible).ilog10() as usize;
                if visible * usize::from(columns + 1) + badge <= usize::from(width) {
                    break;
                }
                visible -= 1;
            }
            if visible > layout.visible {
                layout = Self {
                    height: rows + 1,
                    visible,
                    hidden: count - visible,
                    columns,
                    rows,
                    ..Self::default()
                };
            }
            if visible == count {
                break;
            }
        }
        // Keep the count for narrow panes. Short panes reserve the footer first.
        if layout.visible == 0
            && (max_height >= 4 || width < 6)
            && u32::from(width) >= 2 + count.ilog10()
        {
            layout.height = 2;
            layout.hidden = count;
        }
        layout
    }

    /// Use spare columns for a single-line label without displacing a visible thumbnail.
    pub fn missing_label(
        &self,
        area: Rect,
        tile: &mut Rect,
        index: usize,
        label: &str,
    ) -> (u16, String) {
        let remaining = self.visible.saturating_sub(index + 1);
        let badge = if self.hidden > 0 {
            3 + self.hidden.ilog10() as usize
        } else {
            0
        };
        let reserved = remaining * usize::from(self.columns + 1) + badge;
        let room = usize::from(area.right().saturating_sub(tile.x)).saturating_sub(reserved);
        let text = if label.len() <= room {
            label.to_owned()
        } else {
            label.replace("Image ", "")
        };
        let len = text.len() as u16;
        tile.width = tile.width.max(len.min(room as u16));
        (tile.x + tile.width.saturating_sub(len) / 2, text)
    }

    pub fn tile(&self, area: Rect, index: usize) -> Rect {
        Rect::new(
            area.x + (index - self.start) as u16 * (self.columns + 1),
            area.y,
            self.columns,
            self.rows,
        )
    }
}

#[derive(Default)]
pub struct PreviewRows {
    bounds: Rect,
    next: Position,
    row_height: u16,
}

impl PreviewRows {
    pub fn new(width: u16) -> Self {
        Self {
            bounds: Rect::new(0, 0, width, u16::MAX),
            ..Self::default()
        }
    }

    /// The gap between rows already provides space for the first button.
    pub fn place_preview(&mut self, columns: u16, rows: u16, corners: crate::Corners) -> Rect {
        let extra = if crate::Corners::small(Rect::new(0, 0, columns, rows)) {
            corners.extra_rows(self.bounds.width)
        } else {
            0
        };
        let area = self.place(columns, rows.saturating_add(extra));
        Rect {
            height: rows,
            ..area
        }
    }

    pub fn place(&mut self, columns: u16, rows: u16) -> Rect {
        if self.next.x > 0 && self.next.x.saturating_add(columns) > self.bounds.width {
            self.next.x = 0;
            self.next.y = self
                .next
                .y
                .saturating_add(self.row_height)
                .saturating_add(1);
            self.row_height = 0;
        }
        let area = Rect::new(
            self.next.x,
            self.next.y,
            columns.min(self.bounds.width),
            rows,
        );
        self.next.x = area.right().saturating_add(1);
        self.row_height = self.row_height.max(rows);
        area
    }

    pub fn height(&self) -> u16 {
        self.next.y.saturating_add(self.row_height)
    }
}

/// Assign unused columns to each enlarged image on its row.
pub fn collapse_targets(tiles: &[(Rect, bool)], width: u16) -> Vec<(usize, Rect)> {
    let mut targets = Vec::new();
    let mut slot = 0;
    for row in tiles.chunk_by(|left, right| left.0.y == right.0.y) {
        let right = row.last().map_or(0, |(area, _)| area.right());
        let height = row.iter().map(|(area, _)| area.height).max().unwrap_or(0);
        let blank = Rect::new(right, row[0].0.y, width.saturating_sub(right), height);
        if !blank.is_empty() {
            targets.extend(
                row.iter()
                    .enumerate()
                    .filter_map(|(index, (_, expanded))| expanded.then_some((slot + index, blank))),
            );
        }
        slot += row.len();
    }
    targets
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Inline,
    Lightbox,
}

pub struct Tile {
    pub extent: (u16, u16),
    pub cell_size: (u32, u32),
    pub sixel: bool,
}

impl Tile {
    fn native_size(&self) -> Option<(u32, u32)> {
        let width = u32::from(self.extent.0).checked_mul(self.cell_size.0)?;
        let height = u32::from(self.extent.1).checked_mul(self.cell_size.1)?;
        (width >= 3 && height >= 3).then_some((width, height))
    }

    // Use the original dimensions even when the decoder sampled a large file.
    pub fn content_size((w, h): (u32, u32), width: u32, height: u32) -> (u32, u32) {
        let scale = (f64::from(width - 2) / f64::from(w))
            .min(f64::from(height - 2) / f64::from(h))
            .min(1.0);
        let fit = |axis: u32| ((f64::from(axis) * scale).round() as u32).max(1);
        (fit(w), fit(h))
    }

    pub fn fit_tile(&mut self, source: (u32, u32), surface: Surface) -> Option<(u32, u32)> {
        let (width, height) = self.native_size()?;
        let budget = u64::from(MAX_ATTACHMENT_PIXELS);
        if surface == Surface::Lightbox && u64::from(width) * u64::from(height) <= budget {
            return Some((width, height));
        }

        // Discard unused margins before sacrificing image detail.
        let (w, h) = Self::content_size(source, width, height);
        let cells = |pixels: u32, cell: u32| (pixels + 2).div_ceil(cell) as u16;
        let (cell_width, cell_height) = self.cell_size;
        let mut extent = (cells(w, cell_width), cells(h, cell_height));
        if surface == Surface::Inline {
            // Keep the controls usable even when the source is smaller than one cell.
            extent.0 = extent.0.max(WIDTH.min(self.extent.0));
            extent.1 = extent.1.max(2.min(self.extent.1));
        }
        self.extent = extent;
        let (width, height) = self.native_size()?;
        let count = u64::from(width) * u64::from(height);
        if count <= budget {
            return Some((width, height));
        }

        let ratio = (f64::from(MAX_ATTACHMENT_PIXELS) / count as f64).sqrt();
        let width = ((f64::from(width) * ratio) as u32).clamp(3, MAX_ATTACHMENT_PIXELS / 3);
        let height = ((f64::from(height) * ratio) as u32).clamp(3, MAX_ATTACHMENT_PIXELS / width);
        // Kitty scales a placement. Sixel needs an exact number of cells.
        if self.sixel {
            self.extent = ((width / cell_width) as u16, (height / cell_height) as u16);
            return self.native_size();
        }
        Some((width, height))
    }
}
