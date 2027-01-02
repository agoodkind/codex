//! [ag] Fork state in a chat widget: provider details, MCP commands, usage, and side chat storage.

use super::*;
use crate::bottom_pane::ComposerRenderOptions;
use crate::render::renderable::FlexRenderable;
use crate::render::renderable::RenderableItem;

impl<'a> ComposerRenderOptions<'a> {
    /// Inline chat already reserves a row above the pane. Full-screen chat
    /// puts the shared hint below activity, so separate the whole block here.
    pub(super) fn separate_from_transcript(self, pane: RenderableItem<'a>) -> RenderableItem<'a> {
        if self.composer_gap.is_none() {
            return pane;
        }
        let mut column = FlexRenderable::new();
        column.push(1, RenderableItem::Owned("".into()));
        column.push(0, pane);
        RenderableItem::Owned(Box::new(column))
    }
}

impl ChatWidget {
    pub(super) fn label_agent_activity(
        &mut self,
        mut item: ThreadItemPayload,
    ) -> ThreadItemPayload {
        if let ThreadItemPayload::SubAgentActivity {
            agent_thread_id,
            model,
            ..
        } = &mut item
            && let Ok(id) = ThreadId::from_string(agent_thread_id)
        {
            self.remember_agent_model(id, model.as_deref());
            *model = self.agent_model_name(id);
        }
        item
    }

    pub(crate) fn remember_agent_model(&mut self, id: ThreadId, model: Option<&str>) {
        if let Some(raw) = model.map(str::trim).filter(|s| !s.is_empty()) {
            // A resumed thread can report the session default when its history lacks settings.
            self.fork
                .agent_models
                .entry(id)
                .or_insert_with(|| raw.to_owned());
        }
    }

    pub(crate) fn agent_model_name(&self, id: ThreadId) -> Option<String> {
        self.fork
            .agent_models
            .get(&id)
            .map(|raw| self.model_catalog.display_name(raw).to_owned())
    }
}

mod continuation;
mod coordination;

impl ChatWidget {
    /// Keep active commands available to /ps while hiding the count during a turn.
    pub(super) fn footer_processes(&self) -> &[UnifiedExecProcessSummary] {
        if self.turn_lifecycle.is_running_or_admitted() {
            return &[];
        }
        &self.unified_exec_processes
    }

    pub(super) fn tick_fork(&mut self) {
        self.tick_continuation();
        self.tick_provider_limits();
    }

    pub(super) fn scope_session_header(
        &self,
        mut cell: history_cell::SessionInfoCell,
    ) -> history_cell::SessionInfoCell {
        // [ag] Scope the header to the server and conversation that created it.
        if let (Some(owner), Some(id)) = (self.view_id().backend_id, self.thread_id()) {
            cell.set_update_status(self.app_event_tx.header_update_status(owner.thread(id)));
        }
        cell
    }

    pub(crate) fn fork_command_label(&self) -> &'static str {
        if self.side_conversation_active() {
            "/continue"
        } else {
            "/fork"
        }
    }

    pub(super) fn fork_progress_label(&self) -> &'static str {
        if self.side_conversation_active() {
            "Opening saved session…"
        } else {
            "Forking conversation…"
        }
    }

    pub(crate) fn fork_retry_message(&self) -> &'static str {
        if self.side_conversation_active() {
            "Try /continue after the update finishes."
        } else {
            "This server cannot fork a chat during an update. Try /fork after the update finishes."
        }
    }

    pub(crate) fn question_panel_visible(&self) -> bool {
        self.bottom_pane.question_panel_visible()
    }

    pub(crate) fn can_focus_draft_images(&self) -> bool {
        self.bottom_pane.composer_input_enabled()
            && self
                .bottom_pane
                .composer_draft_preview()
                .1
                .cursor_on_first_visual_line()
    }

    pub(crate) fn draft_images(&self) -> &[crate::bottom_pane::LocalImageAttachment] {
        self.bottom_pane.composer_local_images()
    }

    pub(crate) fn remove_draft_image(
        &mut self,
        image: &crate::bottom_pane::LocalImageAttachment,
        mouse: Option<crossterm::event::MouseEvent>,
    ) -> bool {
        if mouse.is_some_and(|mouse| !self.prepare_composer_mouse(mouse))
            || !self.bottom_pane.remove_draft_image(image)
        {
            return false;
        }
        self.refresh_startup_recovery();
        self.request_redraw();
        true
    }

    pub(crate) fn chat_search_open(&self, query: &str) -> bool {
        self.bottom_pane.chat_search_open(query)
    }

    pub(crate) fn set_chat_search_status(
        &mut self,
        status: crate::task_mentions::ChatSearchStatus,
    ) {
        self.bottom_pane.set_chat_search_status(status);
    }
}

/// Fork state in a chat widget: provider details, MCP commands, usage, and side chat storage.
#[derive(Default)]
pub(crate) struct WidgetForkState {
    pub(super) active_agent_label: Option<String>,
    agent_models: HashMap<ThreadId, String>,
    continuation: continuation::State,
    // Only a live push can trigger a GitHub request.
    pub(crate) live_pushes: HashSet<String>,
    coordination: Option<ModeKind>,
    pub(crate) delegation_panel: Option<Box<codex_settings::subagent::panel::Panel>>,
    pub(crate) delegation_tools: Option<Box<codex_settings::subagent::panel::Permissions>>,
    pub(crate) setup_origin: Option<Box<codex_settings::subagent::TeamList>>,
    missing_team_on_resume: Option<[u8; 16]>,
    pub(crate) team_setup: Option<Box<crate::app::TeamSetup>>,
    pub(crate) delegation_pair: Option<Box<codex_config::config_toml::delegation::Selection>>,
    pub(super) mcp_menu: super::mcp_menu::Menu,
    pub(crate) previews: crate::app::image_previews::Viewer,
    pub(super) offline: offline::Offline,
    pub(in crate::chatwidget) provider_picker: Box<provider_models::ProviderPicker>,
    // Keep discovery and invocation scoped to this editor.
    pub(in crate::chatwidget) mcp_commands: mcp_commands::CommandCatalog,
    pub(crate) provider_usage: Vec<codex_protocol::protocol::ModelTokenUsage>,
    pub(in crate::chatwidget) provider_limits: provider_limits::ProviderLimits,
    pub(crate) background_usage: crate::token_usage::BackgroundUsage,
    pub(crate) side_storage: Option<crate::app_server_session::SideChatStorage>,
    pub(crate) cyber_retry_turn: bool,
}
