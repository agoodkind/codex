use super::*;
use pretty_assertions::assert_eq;
use std::collections::HashMap;

struct TestEnv(HashMap<String, String>);

impl EnvSource for TestEnv {
    fn var(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }
}

fn map_env(pairs: &[(&str, &str)]) -> TestEnv {
    TestEnv(
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
    )
}

#[test]
fn ca_path_prefers_codex_env() {
    let env = map_env(&[
        (CODEX_CA_CERT_ENV, "/tmp/codex.pem"),
        (SSL_CERT_FILE_ENV, "/tmp/fallback.pem"),
    ]);

    assert_eq!(
        env.configured_ca_bundle().map(|bundle| bundle.path),
        Some(PathBuf::from("/tmp/codex.pem"))
    );
}

#[test]
fn ca_path_falls_back_to_ssl_cert_file() {
    let env = map_env(&[(SSL_CERT_FILE_ENV, "/tmp/fallback.pem")]);

    assert_eq!(
        env.configured_ca_bundle().map(|bundle| bundle.path),
        Some(PathBuf::from("/tmp/fallback.pem"))
    );
}

#[test]
fn ca_path_ignores_empty_values() {
    let env = map_env(&[
        (CODEX_CA_CERT_ENV, ""),
        (SSL_CERT_FILE_ENV, "/tmp/fallback.pem"),
    ]);

    assert_eq!(
        env.configured_ca_bundle().map(|bundle| bundle.path),
        Some(PathBuf::from("/tmp/fallback.pem"))
    );
}
