//! Collect explicit config arguments in order before expanding root launch flags.

use crate::MultitoolCli;
use crate::Subcommand;
use clap::CommandFactory;
use clap::FromArgMatches;
use codex_app_server::AppServerTransport;
use codex_utils_cli::CliConfigOverrides;
use codex_utils_cli::collect_config_overrides;
use std::ffi::OsString;

pub(super) fn try_parse_from(
    args: impl IntoIterator<Item = impl Into<OsString>>,
) -> Result<MultitoolCli, clap::Error> {
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let mut command = MultitoolCli::command();
    retired::reject(&mut command, &args)?;
    let mut matches = command.try_get_matches_from_mut(&args)?;
    crate::queue_cmd::validate_options(&command, &matches)?;
    if supplied(&matches, "approvals_reviewer") && supplied(&matches, "auto_review") {
        return Err(command.error(
            clap::error::ErrorKind::ArgumentConflict,
            "--approvals-reviewer cannot be combined with --approve-for-me",
        ));
    }
    let mut cli = MultitoolCli::from_arg_matches_mut(&mut matches)
        .map_err(|error| error.format(&mut command))?;
    if cli.subcommand.is_none() || cli.config_overrides.raw_overrides.is_empty() {
        return Ok(cli);
    }

    // Keep child copies unchanged: dispatch merges apply them after feature overrides.
    cli.config_overrides = collect_config_overrides(MultitoolCli::command(), args)?;
    Ok(cli)
}

mod overrides; // [ag]
mod retired; // [ag]
pub(super) use overrides::expand_flags;
use overrides::supplied;
pub(super) use overrides::validate_server_overrides;

// Shared launch options can be supplied on either side of a subcommand.
#[cfg(test)]
#[path = "config_override_args_tests.rs"]
mod tests;
