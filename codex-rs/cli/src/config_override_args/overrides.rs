use super::*;

pub(in super::super) fn validate_server_overrides(
    server: &crate::AppServerCommand,
    overrides: &CliConfigOverrides,
) -> Result<(), String> {
    // Older launchers replay saved toggles on the default control socket.
    // They may omit both --managed-daemon and --analytics-default-enabled.
    if !overrides.raw_overrides.is_empty()
        && server.subcommand.is_none()
        && matches!(server.listen, AppServerTransport::UnixSocket { .. })
        && AppServerTransport::from_listen_url("unix://")
            .is_ok_and(|daemon| server.listen == daemon)
    {
        let saved_toggle = regex_lite::Regex::new(r"\Afeatures(?:\.[a-z0-9_-]+)+=(?:true|false)\z")
            .map_err(|error| error.to_string())?;
        if overrides
            .raw_overrides
            .iter()
            .all(|entry| saved_toggle.is_match(entry))
        {
            return Ok(());
        }
    }
    overrides.legacy_keys().map(|_| ())
}

pub(super) fn supplied(scope: &clap::ArgMatches, id: &str) -> bool {
    (scope.ids().any(|arg| arg.as_str() == id)
        && scope.value_source(id) == Some(clap::parser::ValueSource::CommandLine))
        || scope
            .subcommand()
            .is_some_and(|(_, child)| supplied(child, id))
}

/// Before expansion, the root contains every explicit `-c` exactly once.
/// Child copies still participate in command-specific precedence during dispatch.
pub(in super::super) fn expand_flags(cli: &mut MultitoolCli) -> anyhow::Result<()> {
    cli.config_overrides
        .raw_overrides
        .extend(cli.feature_toggles.to_overrides()?);
    if let Some(Subcommand::Exec(exec)) = &mut cli.subcommand {
        exec.root_auto_review = cli.interactive.auto_review;
    }
    if !matches!(
        cli.subcommand,
        None | Some(Subcommand::Agents(_) | Subcommand::Resume(_) | Subcommand::Fork(_))
    ) {
        cli.interactive
            .shared
            .take_auto_review_config_overrides(&mut cli.config_overrides);
    }
    Ok(())
}
