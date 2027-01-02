//! Read a mentioned conversation without resuming it or changing its writer.
use super::backend_sessions::BackendSessions;
use super::sidebar::PaneFocus;
use super::sidebar::SidebarContent;
use super::*;
use crate::backend_id::BackendId;
use crate::custom_terminal::Frame;
use crate::thread_transcript::RawReasoningVisibility;
use crate::thread_transcript::TranscriptCells;
use crate::thread_transcript::thread_to_transcript_cells;
use crate::transcript_view::TranscriptView;
use crate::transcript_view::ViewAction;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::Thread;
use codex_app_server_protocol::TurnItemsView;
use crossterm::event::KeyCode;
use crossterm::event::KeyEventKind;
use crossterm::event::MouseButton;
use crossterm::event::MouseEventKind;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Clear;
use ratatui::widgets::Widget;
use std::time::Duration;
use std::time::Instant;
use tokio::sync::oneshot;
use tokio_util::task::AbortOnDropHandle;

#[cfg(test)]
mod tests;

struct Page {
    thread: Thread,
    items: Option<Vec<codex_app_server_protocol::ThreadItem>>,
    cursor: Option<String>,
}

struct Read {
    response: oneshot::Receiver<Result<Page>>,
    older: bool,
    _task: AbortOnDropHandle<()>,
}

pub(super) struct Preview {
    pub(super) previous: Option<(SidebarContent, PaneFocus)>,
    id: ThreadId,
    owner: Option<BackendId>,
    cloud: bool,
    cloud_epoch: std::sync::Weak<()>,
    cloud_target: Option<SessionTarget>,
    pub(super) title: String,
    pub(super) model: Option<String>,
    view: TranscriptView,
    cells: TranscriptCells,
    pending: Option<Read>,
    older_cursor: Option<String>,
    next: Instant,
    error: Option<String>,
    area: Rect,
    button: Rect,
    pressed: bool,
    open: bool,
}

impl Preview {
    fn replace(&mut self, cells: TranscriptCells) {
        if self.cells.len() == cells.len()
            && self
                .cells
                .iter()
                .zip(&cells)
                .all(|(left, right)| Arc::ptr_eq(left, right))
        {
            return;
        }
        if self.view.is_following() && !self.view.has_active_interaction() || self.cells.is_empty()
        {
            self.cells = cells;
            self.view = TranscriptView::default();
        }
    }
    fn reader(&mut self) -> sidebar_reader::SidebarReader<'_> {
        sidebar_reader::SidebarReader {
            view: &mut self.view,
            cells: &self.cells,
        }
    }

    pub(super) fn update_reader(&mut self, frames: &tui::FrameRequester) {
        if self.view.advance_search(&self.cells) {
            frames.schedule_frame();
        }
        if self.view.tick_selection(&self.cells) {
            frames.schedule_frame_in(Duration::from_millis(45));
        }
    }
    pub(super) fn paint(
        &mut self,
        frame: &mut Frame<'_>,
        layout: sidebar_reader::Layout,
        keymap: &RuntimeKeymap,
    ) {
        self.area = layout.area;
        if self.error.is_some() || self.cells.is_empty() {
            self.button = Rect::default();
            Clear.render(self.area, frame.buffer);
            let status = match &self.error {
                Some(error) => Line::from(error.as_str()).red(),
                None => Line::from("Loading transcript...").dim(),
            };
            status.render(self.area, frame.buffer);
            return;
        }
        let action = Line::from(" Open chat ").cyan().underlined();
        self.button = self
            .reader()
            .paint(frame, layout, keymap, true, Some(action))
            .button;
    }
    fn read(
        &mut self,
        mut server: AppServerSession,
        caller: AppServerRequestHandle,
        tui: &tui::Tui,
    ) {
        let id = self.id;
        let cursor = if self.view.is_following() {
            None
        } else {
            self.older_cursor.clone()
        };
        let older = cursor.is_some();
        let (send, response) = oneshot::channel();
        let frames = tui.frame_requester();
        let task = tokio::spawn(async move {
            let request = async {
                if let AppServerRequestHandle::Cloud(handle) = server.request_handle() {
                    color_eyre::eyre::ensure!(
                        crate::task_mentions::cloud_login_is_current(&caller, &handle).await,
                        "Cloud login changed"
                    );
                }
                let mut thread = server.thread_read(id, false).await?;
                color_eyre::eyre::ensure!(
                    !thread.ephemeral,
                    "This chat does not have a saved transcript."
                );
                if thread.history_mode == codex_app_server_protocol::ThreadHistoryMode::Paginated
                    || matches!(server.request_handle(), AppServerRequestHandle::Cloud(_))
                {
                    let page = server
                        .thread_items_page(
                            id,
                            None,
                            cursor,
                            crate::app_server_session::HISTORY_ITEM_PAGE_LIMIT,
                        )
                        .await?;
                    let items = page
                        .data
                        .into_iter()
                        .rev()
                        .map(|entry| entry.item)
                        .collect();
                    return Ok::<Page, color_eyre::Report>(Page {
                        thread,
                        items: Some(items),
                        cursor: page.next_cursor,
                    });
                }
                let page = server
                    .thread_turns_page_with_view(id, cursor, 20, TurnItemsView::Full)
                    .await?;
                thread.turns = page.data.into_iter().rev().collect();
                Ok(Page {
                    thread,
                    items: None,
                    cursor: page.next_cursor,
                })
            };
            let result = match tokio::time::timeout(Duration::from_secs(15), request).await {
                Ok(result) => result,
                Err(_) => Err(color_eyre::eyre::eyre!("Transcript request timed out")),
            };
            let _ = send.send(result);
            frames.schedule_frame();
        });
        self.pending = Some(Read {
            response,
            older,
            _task: AbortOnDropHandle::new(task),
        });
    }
}

impl App {
    pub(crate) fn preview_mention(&mut self, id: ThreadId, cloud: bool) {
        if !self.local_settings.workspace_enabled(&self.config) {
            self.chat_widget
                .add_error_message("Chat previews require the full-screen workspace.".into());
            return;
        }
        let owner = if cloud {
            self.backend_registry.connected_cloud_owner()
        } else {
            Some(self.selected_backend_id())
        };
        let cloud_epoch = Arc::downgrade(&self.backend_registry.cloud_task_epoch);
        self.zoomed_thread = None;
        self.sidebar_mut()
            .open_transcript(sidebar::TranscriptSource::Mention(Box::new(Preview {
                previous: None,
                id,
                owner,
                cloud,
                cloud_epoch,
                cloud_target: None,
                title: "Chat transcript".into(),
                model: None,
                view: TranscriptView::default(),
                cells: Vec::new(),
                pending: None,
                older_cursor: None,
                next: Instant::now(),
                error: None,
                area: Rect::default(),
                button: Rect::default(),
                pressed: false,
                open: false,
            })));
    }
    pub(super) fn focused_transcript(&self) -> &TranscriptView {
        self.focused_mention().unwrap_or(&self.transcript_view)
    }

    pub(super) fn focused_mention(&self) -> Option<&TranscriptView> {
        let pane = self.sidebar()?;
        (self.panel_focus() == Some(PaneFocus::Sidebar)
            && pane.visible_content() == Some(SidebarContent::Preview))
        .then_some(&pane.preview.as_ref()?.view)
    }
    pub(super) fn mention_preview_input(&mut self, tui: &mut tui::Tui, event: &TuiEvent) -> bool {
        let focused = self.panel_focus() == Some(PaneFocus::Sidebar);
        let parent = self.sidebar_parent();
        let Some(p) = self
            .threads
            .sidebars
            .get_mut(&parent)
            .and_then(|pane| pane.preview_mut())
        else {
            return false;
        };
        let mut action = None;
        match event {
            TuiEvent::Paste(text) if focused && p.view.is_search_editing() => {
                p.view.paste_search(text);
            }
            TuiEvent::Key(k) if focused && p.view.has_active_interaction() => {
                action = p.view.handle_key(*k, &p.cells);
            }
            TuiEvent::Key(k) if focused && k.kind != KeyEventKind::Release => {
                match p.reader().key(*k, &self.keymap) {
                    sidebar_reader::Action::Navigate => {}
                    sidebar_reader::Action::Close => {
                        self.sidebar_mut().remove_preview();
                        tui.frame_requester().schedule_frame();
                        return true;
                    }
                    sidebar_reader::Action::Unhandled
                        if k.code == KeyCode::Enter && k.modifiers.is_empty() =>
                    {
                        p.open = !p.button.is_empty()
                    }
                    sidebar_reader::Action::Unhandled => {
                        return k.modifiers.is_empty() || k.modifiers == KeyModifiers::SHIFT;
                    }
                }
            }
            TuiEvent::Paste(_) if focused => return true,
            TuiEvent::Mouse(m) => {
                let point = (m.column, m.row).into();
                if !p.area.contains(point) {
                    p.pressed = false;
                    if matches!(m.kind, MouseEventKind::Down(MouseButton::Left)) {
                        self.sidebar_mut()
                            .show(SidebarContent::Preview, PaneFocus::Main);
                    }
                    return false;
                }
                if m.kind == MouseEventKind::Down(MouseButton::Left) {
                    p.pressed = p.button.contains(point);
                }
                if m.kind == MouseEventKind::Up(MouseButton::Left) && std::mem::take(&mut p.pressed)
                {
                    p.open = p.button.contains(point);
                } else if !p.pressed {
                    action = p.view.handle_mouse(*m, &p.cells);
                }
                if !focused && m.kind == MouseEventKind::Down(MouseButton::Left) {
                    self.sidebar_mut()
                        .show(SidebarContent::Preview, PaneFocus::Sidebar);
                }
            }
            _ => return false,
        }
        if let Some(action) = action {
            match action {
                ViewAction::OpenLink(url)
                    if crate::terminal_hyperlinks::web_destination(&url).is_some() =>
                {
                    self.open_url_in_browser(url)
                }
                _ => {
                    if let Some(p) = self.sidebar_mut().preview_mut()
                        && let Some((count, result)) = p.view.copy_action(
                            tui,
                            &p.cells,
                            &action,
                            crate::clipboard_copy::CopyFormat::Markdown,
                        )
                    {
                        p.view.show_copy_feedback(&result, count);
                    }
                }
            }
        }
        tui.frame_requester().schedule_frame();
        true
    }
    pub(super) async fn tick_preview(
        &mut self,
        tui: &mut tui::Tui,
        backends: &mut BackendSessions,
    ) -> Result<AppRunControl> {
        if !self.conversation_focus_available(tui) {
            return Ok(AppRunControl::Continue);
        }
        let Some(p) = self
            .sidebar()
            .filter(|s| s.visible_content() == Some(SidebarContent::Preview))
            .and_then(|s| s.preview.as_ref())
        else {
            return Ok(AppRunControl::Continue);
        };
        let id = p.id;
        let owner = p.owner.filter(|&owner| {
            self.backend_registry.is_cloud(owner) == p.cloud
                && (!p.cloud
                    || (p.cloud_epoch.upgrade().is_some()
                        && self.backend_registry.connected_cloud_owner() == Some(owner)))
                && self.check_thread_owner(owner.thread(id)).is_ok()
        });
        let Some(slot) = owner.and_then(|o| backends.listening_slot(o)) else {
            if let Some(p) = self.sidebar_mut().preview_mut() {
                p.pending = None;
                p.error = Some("This chat is unavailable.".into());
                p.cells.clear();
            }
            return Ok(AppRunControl::Continue);
        };
        if p.open {
            let target = self
                .sidebar_mut()
                .preview_mut()
                .and_then(|p| p.cloud_target.take());
            self.sidebar_mut().remove_preview();
            if let Some(target) = target {
                self.app_event_tx
                    .send(AppEvent::ResumeBackendSession(target));
                return Ok(AppRunControl::Continue);
            }
            return Box::pin(thread_links::open_thread_link(
                self,
                tui,
                backends.session_at_mut(slot),
                id,
            ))
            .await;
        }
        let live = self
            .view_for_thread(id)
            .filter(|_| !p.cloud)
            .filter(|v| v.event_store().is_some() && !v.transcript_cells.is_empty())
            .map(|v| {
                (
                    v.chat_widget.thread_name(),
                    v.chat_widget.current_model().to_owned(),
                    v.transcript_cells.clone(),
                )
            });
        let caller = backends
            .session_at(backends.registered_slot(self.selected_backend_id()))
            .request_handle();
        let Some(p) = self.sidebar_mut().preview_mut() else {
            return Ok(AppRunControl::Continue);
        };
        if let Some((title, model, cells)) = live {
            p.model = Some(model);
            if let Some(title) = title {
                p.title = title;
            }
            p.pending = None;
            p.error = None;
            p.replace(cells);
            return Ok(AppRunControl::Continue);
        }
        if let Some(read) = &mut p.pending {
            let result = match read.response.try_recv() {
                Ok(result) => result,
                Err(oneshot::error::TryRecvError::Empty) => return Ok(AppRunControl::Continue),
                Err(_) => Err(color_eyre::eyre::eyre!("Transcript request stopped")),
            };
            let older = read.older;
            p.pending = None;
            match result {
                Ok(Page {
                    thread,
                    items,
                    cursor,
                }) => {
                    if p.cloud {
                        p.cloud_target = Some(SessionTarget {
                            backend_id: backends.session_at(slot).backend_id(),
                            path: thread.path.clone(),
                            thread_id: id,
                            cwd: Some(thread.cwd.to_path_buf()),
                            history_mode: Some(thread.history_mode),
                        });
                    }
                    p.model = thread.model.clone();
                    p.title = thread
                        .name
                        .clone()
                        .unwrap_or_else(|| "Chat transcript".into());
                    p.error = None;
                    let header = crate::history_cell::SessionHeaderHistoryCell::new(
                        thread.model.clone().unwrap_or_default(),
                        thread.reasoning_effort.clone(),
                        thread.cwd.to_path_buf(),
                        codex_build_info::runtime_version(),
                    );
                    let cells = if let Some(items) = items {
                        let cells = crate::thread_transcript::thread_entries_to_transcript_cells(
                            Some(id),
                            thread.cwd.as_path(),
                            items,
                            RawReasoningVisibility::Hidden,
                            None,
                        );
                        if cells.is_empty() && cursor.is_none() && !older {
                            thread_to_transcript_cells(thread, RawReasoningVisibility::Hidden, None)
                        } else {
                            cells
                        }
                    } else {
                        thread_to_transcript_cells(thread, RawReasoningVisibility::Hidden, None)
                    };
                    if older && !p.view.is_following() {
                        let count = cells.len();
                        let start = usize::from(p.cells.first().is_some_and(|cell| {
                            cell.as_any()
                                .is::<crate::history_cell::SessionHeaderHistoryCell>()
                        }));
                        p.cells.splice(start..start, cells);
                        p.view.history_loaded(&p.cells, start..start + count);
                        p.older_cursor = cursor;
                    } else if !older && p.view.is_following() {
                        p.older_cursor = cursor;
                        let mut cells = cells;
                        cells.insert(0, Arc::new(header));
                        p.replace(cells);
                    }
                }
                Err(e) => p.error = Some(format!("Cannot read chat: {e}")),
            }
            p.next = Instant::now() + Duration::from_secs(if p.error.is_some() { 5 } else { 2 });
        }
        if p.view.has_active_interaction() {
            return Ok(AppRunControl::Continue);
        }
        if !p.view.is_following() && p.error.is_none() {
            if p.older_cursor.is_none() || !p.view.near_start(&p.cells) {
                return Ok(AppRunControl::Continue);
            }
            p.next = Instant::now();
        }
        let delay = p.next.saturating_duration_since(Instant::now());
        if delay.is_zero() {
            p.read(backends.session_at(slot).request_view(), caller, tui);
        } else {
            tui.frame_requester().schedule_frame_in(delay);
        }
        Ok(AppRunControl::Continue)
    }
}
