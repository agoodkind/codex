//! [ag] Classify proxy requests before transport and reporting.

use crate::config::NetworkMode;
use crate::runtime::HostMitmRequirement;
use rama_http::Request;
use rama_http::headers::HeaderMapExt;
use rama_http::headers::Host;
use rama_net::http::RequestContext;

pub(crate) fn validate_absolute_form_host_header(
    req: &Request,
    request_ctx: &RequestContext,
) -> Result<(), &'static str> {
    if req.uri().scheme_str().is_none() {
        return Ok(());
    }

    let Some(host_header) = req
        .headers()
        .typed_try_get::<Host>()
        .map_err(|_| "invalid Host header")?
    else {
        return Ok(());
    };

    if host_header.0.host != request_ctx.authority.host {
        return Err("Host header does not match request target");
    }

    if let Some(host_port) = host_header.0.port {
        if Some(host_port) != request_ctx.authority.port {
            return Err("Host header does not match request target");
        }
        return Ok(());
    }

    if !request_ctx.authority_has_default_port() {
        return Err("Host header does not match request target");
    }

    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SocksMitmMode {
    Disabled,
    Enabled,
    DetectProtocol(crate::brokered_tunnel::BrokeredProtocols),
}

pub(crate) struct SocksRequestPolicy {
    pub(crate) https_target: bool,
    pub(crate) method_allowed: bool,
    pub(crate) unsupported_hook_protocol: bool,
    pub(crate) mitm: SocksMitmMode,
}

impl SocksRequestPolicy {
    pub(crate) fn classify(mode: NetworkMode, requirement: HostMitmRequirement, port: u16) -> Self {
        let brokered_http =
            matches!(requirement, HostMitmRequirement::Credential(protocols) if protocols.http);
        let https_target = port == 443;
        let mitm = if mode == NetworkMode::Limited && !brokered_http {
            SocksMitmMode::Enabled
        } else {
            match requirement {
                HostMitmRequirement::None => SocksMitmMode::Disabled,
                HostMitmRequirement::Credential(protocols) => {
                    SocksMitmMode::DetectProtocol(protocols)
                }
                HostMitmRequirement::Always => SocksMitmMode::Enabled,
            }
        };
        Self {
            https_target,
            method_allowed: mode != NetworkMode::Limited || https_target || brokered_http,
            unsupported_hook_protocol: requirement == HostMitmRequirement::Always && !https_target,
            mitm,
        }
    }
}

#[cfg(test)]
mod tests;
