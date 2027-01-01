use crate::OutboundProxyRoute;

// [ag] A connection can only serve requests that use the same route and trust inputs.
#[derive(Clone, Hash, PartialEq, Eq)]
pub(crate) struct TransportKey {
    route: OutboundProxyRoute,
    trust: CertificateEnvironment,
}

#[derive(Clone, Hash, PartialEq, Eq)]
pub struct CertificateEnvironment(Option<[Option<String>; 3]>);

impl CertificateEnvironment {
    pub fn current() -> Self {
        Self(codex_launch_environment::snapshot().map(|environment| {
            ["CODEX_CA_CERTIFICATE", "SSL_CERT_FILE", "SSL_CERT_DIR"]
                .map(|name| environment.vars().get(name).cloned())
        }))
    }
}

impl TransportKey {
    pub(crate) fn new(route: &OutboundProxyRoute) -> Self {
        let trust = CertificateEnvironment::current();
        Self {
            route: route.clone(),
            trust,
        }
    }
}
