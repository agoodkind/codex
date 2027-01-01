//! [ag] Resolve trust for each new handshake while existing sockets retain their configuration.

use super::WebSocketTlsMode;
use codex_http_client::BuildCustomCaTransportError;
use codex_http_client::build_rustls_client_config_with_custom_ca;
use rustls::ClientConfig;
use std::io;
use std::sync::Arc;

#[derive(Clone)]
pub(super) enum ConnectorTls {
    Fixed(Option<Arc<ClientConfig>>),
    Codex(Arc<std::sync::Mutex<CachedTls>>),
}

pub(super) struct CachedTls {
    environment: codex_http_client::CertificateEnvironment,
    config: Arc<ClientConfig>,
}

impl ConnectorTls {
    pub(super) fn new(tls_mode: WebSocketTlsMode) -> Result<Self, BuildCustomCaTransportError> {
        Ok(match tls_mode {
            WebSocketTlsMode::ExplicitCodexTls => {
                Self::Codex(Arc::new(std::sync::Mutex::new(CachedTls {
                    environment: codex_http_client::CertificateEnvironment::current(),
                    config: build_rustls_client_config_with_custom_ca()?,
                })))
            }
            WebSocketTlsMode::Rustls(config) => Self::Fixed(Some(config)),
            WebSocketTlsMode::TungsteniteDefault => Self::Fixed(None),
        })
    }

    // [ag] Refresh trust before a new handshake. Existing sockets keep their TLS settings.
    pub(super) fn current(&self) -> io::Result<Option<Arc<ClientConfig>>> {
        let cache = match self {
            Self::Fixed(config) => return Ok(config.clone()),
            Self::Codex(cache) => cache,
        };
        let environment = codex_http_client::CertificateEnvironment::current();
        let mut cached = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cached.environment != environment {
            cached.config = build_rustls_client_config_with_custom_ca()?;
            cached.environment = environment;
        }
        Ok(Some(Arc::clone(&cached.config)))
    }
}
