//! [ag] Use the release cell to select a chat, then reserve its draft until the image arrives.

use super::*;
use crate::chatwidget::ClipboardPasteContext;
use crate::clipboard_paste::image_job::ImageJob;
use crate::clipboard_paste::image_job::Progress;
use crate::image_drop::DropSession;
use crate::image_drop::Outcome;
use ratatui::layout::Position;
use std::io;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(super) struct ChatImageDrop {
    session: DropSession,
    reservation: Option<Reservation>,
}

struct Reservation {
    cancel: CancellationToken,
    sender: std::sync::mpsc::Sender<Progress>,
}

impl ChatImageDrop {
    pub(super) fn cancelled(&self) -> bool {
        self.reservation
            .as_ref()
            .is_some_and(|r| r.cancel.is_cancelled())
    }
}

impl App {
    fn image_drop_target(&self, tui: &tui::Tui, screen: Rect, point: Position) -> Option<ThreadId> {
        if !self.conversation_focus_available(tui)
            || self.reconnect.offline
            || self.pane_resize.is_some()
            || self.divider_drag.is_some()
            || self.sidebar().is_some_and(|pane| pane.close.is_some())
        {
            return None;
        }
        let painted = self.conversation_frame.side_pane()?;
        let current = side_pane::layout(self, tui, screen)?;
        if &current != painted {
            return None;
        }
        let id = if painted.passive.contains(point) {
            painted.passive_thread
        } else if painted.focused.contains(point) {
            self.current_displayed_thread_id()?
        } else {
            return None;
        };
        let chat = &self.view_for_thread(id)?.chat_widget;
        (!self.agents().is_parent_owned(id) && !chat.is_read_only_view() && !chat.has_active_view())
            .then_some(id)
    }

    pub(crate) fn cancel_image_drop(&mut self) -> io::Result<()> {
        self.abort_image_drop(&mut io::stdout())
    }

    fn abort_image_drop(&mut self, output: &mut impl io::Write) -> io::Result<()> {
        self.clear_drop_reservation();
        self.image_drop.session.finish(false, output)
    }

    fn clear_drop_reservation(&mut self) {
        // Switching widgets and replacing the draft both invalidate the original image job.
        if let Some(reservation) = self.image_drop.reservation.take()
            && !reservation.cancel.is_cancelled()
        {
            self.chat_widget.cancel_image_paste();
        }
    }

    pub(crate) async fn handle_image_drop(
        &mut self,
        tui: &mut tui::Tui,
        app_server: &mut AppServerSession,
        frame: &[u8],
    ) -> Result<()> {
        self.receive_image_drop(tui, app_server, frame, &mut io::stdout())
            .await
    }

    pub(super) async fn receive_image_drop(
        &mut self,
        tui: &mut tui::Tui,
        app_server: &mut AppServerSession,
        frame: &[u8],
        output: &mut impl io::Write,
    ) -> Result<()> {
        let point = self.image_drop.session.position(frame);
        if self.image_drop.cancelled() || (point.is_some() && self.image_drop.reservation.is_some())
        {
            self.abort_image_drop(output)?;
        }
        let target = if let Some(point) = point {
            let screen = tui.prepare_draw_size()?;
            self.image_drop_target(tui, screen.into(), point)
        } else {
            None
        };
        let outcome = self
            .image_drop
            .session
            .handle(frame, target.is_some(), output)?;
        match outcome {
            Outcome::Pending => {}
            Outcome::Cancelled => self.clear_drop_reservation(),
            Outcome::Error(error) => {
                self.clear_drop_reservation();
                self.chat_widget.add_error_message(error);
            }
            Outcome::Started => {
                if let Some(id) = target
                    && let Err(error) = self.focus_image_target(tui, app_server, id).await
                {
                    self.chat_widget.add_error_message(error.to_string());
                }
                if self.image_drop.reservation.is_none() {
                    self.abort_image_drop(output)?;
                }
            }
            Outcome::Images(paths) => {
                let inserted = self.insert_dropped_images(paths);
                self.image_drop.session.finish(inserted, output)?;
            }
        }
        Ok(())
    }

    async fn focus_image_target(
        &mut self,
        tui: &mut tui::Tui,
        app_server: &mut AppServerSession,
        id: ThreadId,
    ) -> Result<()> {
        if self.current_displayed_thread_id() != Some(id) {
            // Rebuilding a parked composer restores its text with the cursor at the end.
            // Reserve the image at the cursor the draft had before the switch.
            let Some(view) = self.view_for_thread_mut(id) else {
                return Ok(());
            };
            let cursor = view.chat_widget.composer_draft_snapshot().cursor;
            self.toggle_side_conversation(tui, app_server).await?;
            if self.current_displayed_thread_id() != Some(id) {
                return Ok(());
            }
            self.chat_widget.set_composer_cursor(cursor);
        }
        if self.chat_widget.is_read_only_view() || !self.conversation_focus_available(tui) {
            return Ok(());
        }
        self.focus_workspace_composer(tui);
        // The composer protects the reserved insertion point while the terminal sends the data.
        let (job, sender) = ImageJob::new(Instant::now() + Duration::from_secs(30));
        let cancel = job.cancel.clone();
        self.chat_widget
            .start_image_paste(ClipboardPasteContext::Composer, |_| Ok(job));
        if !cancel.is_cancelled() {
            self.image_drop.reservation = Some(Reservation { cancel, sender });
        }
        Ok(())
    }

    fn insert_dropped_images(&mut self, paths: Vec<tempfile::TempPath>) -> bool {
        let Some(reservation) = self.image_drop.reservation.take() else {
            return false;
        };
        if reservation.cancel.is_cancelled() {
            return false;
        }
        for path in paths {
            if reservation.sender.send(Progress::Writing(path)).is_err() {
                return false;
            }
        }
        let visible = self.overlay.is_none();
        reservation.sender.send(Progress::Done(Ok(()))).is_ok()
            && self
                .chat_widget
                .finish_image_paste(&TuiEvent::Draw, visible)
    }
}
