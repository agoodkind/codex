use super::*;

#[derive(Clone, Default)]
pub(super) struct TaskToolStore(Option<AbsolutePathBuf>);

impl TaskToolStore {
    pub(super) fn new(directory: AbsolutePathBuf) -> Self {
        Self(Some(directory))
    }

    fn contains(&self, thread: ThreadId) -> bool {
        self.0
            .as_ref()
            .is_some_and(|directory| directory.join(thread.to_string()).is_file())
    }

    fn register(&self, thread: ThreadId) -> std::io::Result<()> {
        if let Some(directory) = &self.0 {
            std::fs::create_dir_all(directory)?;
            std::fs::write(directory.join(thread.to_string()), [])?;
        }
        Ok(())
    }
}

impl AppServerSession {
    /// Carry capabilities that may exist only in memory when the optional cache is unwritable.
    pub(crate) fn inherit_task_tool_capabilities(&mut self, previous: &Self) {
        self.task_tool_threads.inherit(&previous.task_tool_threads);
    }

    pub(crate) fn task_tools_available(&self, thread_id: ThreadId) -> bool {
        self.task_tool_threads
            .available(thread_id, self.dynamic_tool_mcp.is_some(), || {
                self.task_tool_capabilities.contains(thread_id)
            })
    }

    pub(crate) fn remember_task_tool_thread(&mut self, thread_id: ThreadId) {
        if self
            .task_tool_threads
            .register(thread_id, self.dynamic_tool_mcp.is_some())
            && let Err(error) = self.task_tool_capabilities.register(thread_id)
        {
            tracing::warn!(%error, %thread_id, "failed to persist task-reference capability");
        }
    }
}
