//! [ag] Ask the app server to promote a side chat and check the returned child.

use super::*;
use codex_session_fork_policy::ForkReply;
use codex_session_fork_policy::Promotion;

impl AppServerSession {
    // [ag] A side chat can become a saved main chat even when its source is temporary.
    pub(crate) async fn fork_current_session(
        &mut self,
        local_settings: &LocalSettings,
        mut config: Config,
        parent_permissions: Option<&ConfirmedPermissions>,
        thread_id: ThreadId,
        from_side: bool,
        selected_profile: Option<&PermissionProfileSelection>,
    ) -> Result<AppServerStartedThread> {
        let presentation = if from_side {
            config.ephemeral = false;
            ForkPresentation::FromSideConversation
        } else {
            ForkPresentation::Regular
        };
        let child = self
            .fork_thread_at_with_presentation(
                local_settings,
                config,
                thread_id,
                /*last_turn_id*/ None,
                /*before_turn_id*/ None,
                ForkGoalContinuation::StartIfIdle,
                presentation,
                selected_profile,
                ForkPermissionMode::InheritSaved,
                ForkConfigSource::Session(parent_permissions),
            )
            .await?;
        self.instruct_chat_fork(thread_id, child.session.thread_id)
            .await?;
        Ok(child)
    }

    pub(super) async fn instruct_chat_fork(
        &mut self,
        parent: ThreadId,
        id: ThreadId,
    ) -> Result<()> {
        if self.thread_params_mode == ThreadParamsMode::Cloud {
            return Ok(());
        }
        color_eyre::eyre::ensure!(id != parent, "The server returned the original chat.");
        let instruction = codex_context_fragments::chat_fork_instruction();
        if let Err(err) = self.thread_inject_items(id, vec![instruction]).await {
            self.thread_unsubscribe(id).await?;
            return Err(err.wrap_err(format!("Could not save the instruction for fork {id}")));
        }
        Ok(())
    }

    pub(super) fn configure_side_promotion(&self, params: &mut ThreadForkParams) {
        // Release the embedded writer as soon as the originating CLI unsubscribes.
        if self.uses_embedded_app_server() {
            params
                .config
                .get_or_insert_with(Default::default)
                .insert("thread_unload_delay_secs".into(), serde_json::json!(0));
        }
        params.thread_source = Some(ThreadSource::Feature(
            codex_protocol::protocol::ThreadSource::TUI_SIDE_CHAT_FORK.to_string(),
        ));
    }

    pub(super) async fn failed_promotion_history(
        &mut self,
        child_id: &str,
        error: color_eyre::Report,
    ) -> Result<AppServerStartedThread> {
        let child = ThreadId::from_string(child_id)?;
        self.thread_unsubscribe(child).await?;
        Err(error.wrap_err(format!(
            "Could not load the history of fork {child}. The side chat is still open"
        )))
    }
}

impl ForkPresentation {
    /// Only a confirmed child can enter the normal fork cleanup path.
    pub(super) fn unsupported_side_fork(self, source: ThreadId, thread: &Thread) -> Result<bool> {
        if self != Self::FromSideConversation {
            return Ok(false);
        }
        let reply = ForkReply {
            id: &thread.id,
            parent_id: thread.forked_from_id.as_deref(),
            user_source: thread.thread_source == Some(ThreadSource::User),
            ephemeral: thread.ephemeral,
            attached: thread.attached_to_thread_id.is_some(),
        };
        match reply.promotion(&source.to_string()) {
            Promotion::WrongSource => {
                color_eyre::eyre::bail!("The server did not fork the selected side chat.");
            }
            Promotion::Unsupported => Ok(true),
            Promotion::Saved => Ok(false),
        }
    }
}
