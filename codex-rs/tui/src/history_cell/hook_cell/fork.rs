use super::HookCell;
use super::HookOutputEntry;
use super::HookOutputEntryKind;
use super::HookRunCell;
use super::HookRunState;
use super::HookRunStatus;
use codex_ansi_escape::ansi_escape_line;
use ratatui::text::Line;

pub(super) fn push_command(
    lines: &mut Vec<Line<'static>>,
    status: HookRunStatus,
    command: Option<&str>,
) {
    if status == HookRunStatus::Blocked
        && let Some(command) = command
    {
        for (index, part) in command.lines().enumerate() {
            let prefix = if index == 0 { "  $ " } else { "    " };
            lines.push(format!("{prefix}{}", part.replace(char::is_control, " ")).into());
        }
    }
}

impl HookCell {
    // Codex commits each completed hook separately. Never hide a mixed batch.
    pub(super) fn block_ids(&self) -> Vec<String> {
        match self.blocked_run() {
            Some((id, _)) => vec![format!("hook:{id}")],
            None => Vec::new(),
        }
    }

    fn blocked_run(&self) -> Option<(&str, &[HookOutputEntry])> {
        match self.runs.as_slice() {
            [
                HookRunCell {
                    id,
                    state:
                        HookRunState::Completed {
                            status: HookRunStatus::Blocked,
                            entries,
                        },
                    ..
                },
            ] => Some((id, entries)),
            _ => None,
        }
    }

    pub(crate) fn block_label(&self) -> Option<String> {
        let (_, entries) = self.blocked_run()?;
        let first_line = entries
            .iter()
            .filter(|entry| entry.kind != HookOutputEntryKind::Context)
            .flat_map(|entry| entry.text.lines())
            .map(|line| {
                ansi_escape_line(line)
                    .to_string()
                    .replace(char::is_control, " ")
            })
            .find(|line| !line.trim().is_empty());
        Some(first_line.map_or_else(|| "Blocked by hook".into(), |line| line.trim().to_owned()))
    }
}
