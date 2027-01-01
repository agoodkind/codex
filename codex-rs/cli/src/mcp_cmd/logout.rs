use super::*;

pub(super) enum Target<'a> {
    Disabled,
    Enterprise,
    Http(&'a str),
}

pub(super) fn target(
    server: &McpServerConfig,
    storage: OAuthCredentialsStoreMode,
) -> Result<Target<'_>> {
    if storage == OAuthCredentialsStoreMode::Disabled {
        return Ok(Target::Disabled);
    }
    if matches!(server.auth, McpServerAuth::EmaAuth) {
        #[cfg(target_os = "macos")]
        if storage == OAuthCredentialsStoreMode::File {
            bail!(
                "Enterprise MCP logout requires Keychain. Set `mcp_oauth_credentials_store` to `keyring` or `auto`."
            );
        }
        return Ok(Target::Enterprise);
    }
    match &server.transport {
        McpServerTransportConfig::StreamableHttp { url, .. } => Ok(Target::Http(url)),
        _ => bail!("OAuth logout is only supported for streamable_http transports."),
    }
}
