//! [ag] Let a second press select text before a single click closes the result.

use super::*;
use crate::text_selection::MULTI_CLICK_INTERVAL;
use std::time::Duration;
use std::time::Instant;

pub(super) struct DetailClick {
    point: ScreenPosition,
    ids: Vec<String>,
    deadline: Option<Instant>,
}

impl TranscriptView {
    fn detail_target(&self, point: ScreenPosition) -> Option<&[String]> {
        if self.detailed
            || self.mode != HistoryRenderMode::Rich
            || self.is_select_mode()
            || !self.area.contains(point)
            || self.raw_link_at(point).is_some()
        {
            return None;
        }
        let visible = self.visible_row(point.y)?;
        let layout = &visible.layout;
        layout.disclosure_row()?;
        if !layout.inside_detail(visible.row, point.x - self.area.x) {
            return None;
        }
        // Input controls share the result's bar. Only a call starts a new result.
        let ids = layout
            .tool_controls()
            .rev()
            .find(|(row, id)| *row < visible.row && !id.starts_with("input:"))
            .map_or(&visible.activity_ids[..], |(_, id)| {
                std::slice::from_ref(id)
            });
        self.disclosure.is_expanded(ids).then_some(ids)
    }

    pub(in crate::transcript_view) fn press_detail(&mut self, point: ScreenPosition) {
        self.disclosure.detail_click = self.detail_target(point).map(|ids| DetailClick {
            point,
            ids: ids.to_vec(),
            deadline: None,
        });
    }

    pub(in crate::transcript_view) fn release_detail(&mut self, point: ScreenPosition) {
        let Some(mut click) = self.disclosure.detail_click.take() else {
            return;
        };
        if point == click.point
            && let Some((pressed, _, _, 1)) = self.last_click
            && self.detail_target(point) == Some(&click.ids)
        {
            click.deadline = Some(pressed + MULTI_CLICK_INTERVAL);
            self.disclosure.detail_click = Some(click);
        }
    }

    pub(crate) fn cancel_detail_click(&mut self) {
        self.disclosure.detail_click = None;
    }

    pub(crate) fn advance_detail_click(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        now: Instant,
    ) -> Option<Duration> {
        let deadline = self.disclosure.detail_click.as_ref()?.deadline?;
        if now < deadline {
            return Some(deadline - now);
        }
        let click = self.disclosure.detail_click.take()?;
        if self.detail_target(click.point) == Some(&click.ids)
            && let Some(index) = self.canonical_activity_index(cells, &click.ids)
        {
            self.toggle_activity(cells, index, click.ids);
        }
        None
    }
}
