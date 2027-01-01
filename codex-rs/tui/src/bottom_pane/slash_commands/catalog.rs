//! [ag] Share command eligibility across completion, exact lookup, and queued input.

use super::BuiltinCommandFlags;
use super::ServiceTierCommand;
use super::SlashCommand;
use super::SlashCommandItem;
use crate::slash_command::built_in_slash_commands;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Surface {
    Input,
    Popup,
    Exact,
}

impl BuiltinCommandFlags {
    fn allows(self, cmd: SlashCommand, surface: Surface) -> bool {
        use SlashCommand::*;
        let enabled = match cmd {
            ElevateSandbox => self.allow_elevate_sandbox,
            Plan | Coordination => self.collaboration_modes_enabled,
            Apps => self.connectors_enabled,
            Plugins => self.plugins_command_enabled,
            Usage => surface == Surface::Exact || self.token_activity_command_enabled,
            Goal => self.goal_command_enabled,
            Persistent => self.persistent_command_description.is_some(),
            Pets => self.pets_command_enabled,
            Dot => self.dots_enabled,
            Worktree => self.worktrees_enabled,
            Voice => self.voice_command_enabled,
            Daybreak => surface == Surface::Exact || self.daybreak_command_description.is_some(),
            Continue => self.side_conversation_active,
            _ => true,
        };
        if !enabled {
            return false;
        }
        match surface {
            Surface::Exact => true,
            Surface::Input => {
                !self.side_conversation_active || cmd.available_in_side_conversation()
            }
            // The popup can show disabled commands with a reason.
            Surface::Popup => {
                !(self.side_conversation_active && cmd == Fork)
                    && !cmd.command().starts_with("debug")
                    && cmd != Apps
            }
        }
    }

    pub(super) fn catalog(
        self,
        surface: Surface,
    ) -> impl Iterator<Item = (&'static str, SlashCommand)> {
        built_in_slash_commands()
            .into_iter()
            .filter(move |(_, cmd)| self.allows(*cmd, surface))
    }
}

pub(crate) fn builtins_for_input(flags: BuiltinCommandFlags) -> Vec<(&'static str, SlashCommand)> {
    flags.catalog(Surface::Input).collect()
}

pub(crate) fn commands_for_popup(
    flags: BuiltinCommandFlags,
    service_tier_commands: &[ServiceTierCommand],
) -> Vec<SlashCommandItem> {
    let mut commands = Vec::new();
    for (_, cmd) in flags.catalog(Surface::Popup) {
        commands.push(SlashCommandItem::Builtin(cmd));
        if cmd == SlashCommand::Model && flags.service_tier_commands_enabled {
            commands.extend(
                service_tier_commands
                    .iter()
                    .cloned()
                    .map(SlashCommandItem::ServiceTier),
            );
        }
    }
    commands
}
