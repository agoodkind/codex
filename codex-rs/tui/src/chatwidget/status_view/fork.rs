//! [ag] Fork additions to `status_view`.

use super::*;

// [ag] Use the painted field values and links even if an update arrives before a click.
#[derive(Default)]
pub(in crate::chatwidget) struct PaintedStatus {
    pub(super) area: Rect,
    pub(super) tabs: Vec<(usize, Rect)>,
    pub(super) body: Rect,
    pub(super) offset: usize,
    pub(super) tab: StatusTab,
    pub(super) footer: HyperlinkLine,
}

impl crate::chatwidget::ChatWidget {
    pub(crate) fn selectable_view_area(&self) -> Option<Rect> {
        self.bottom_pane.selectable_view_area()
    }

    pub(crate) fn handle_rendered_mouse(&mut self, mouse: MouseEvent) {
        self.bottom_pane.handle_rendered_mouse(mouse);
    }
}

impl StatusView {
    // [ag] Mouse and keyboard navigation both refresh Updates on entry.
    pub(in crate::chatwidget) fn switch_tab(&mut self, index: usize) {
        let titles = self.report.tab_titles();
        if index >= titles.len() || self.tab == index {
            return;
        }
        self.tab = index;
        self.viewport.get_mut().reset();
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if titles[self.tab] == "Updates" {
            let tx = self.tx.clone();
            if let Err(error) =
                crate::fork_update::inspect(move || tx.send(AppEvent::ForkStatusChanged))
            {
                tracing::warn!("Cannot start release check. {error:#}");
            }
        }
    }
}
