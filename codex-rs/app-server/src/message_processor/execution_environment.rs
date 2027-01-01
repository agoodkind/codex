use codex_otel::auth_storage::AuthStorageOriginator;
use codex_protocol::launch_environment;
use std::future::Future;

pub(super) struct RequestEnvironment(AuthStorageOriginator);

impl RequestEnvironment {
    pub(super) fn for_client(client_name: Option<&str>) -> Self {
        Self(AuthStorageOriginator::from_client_name(
            client_name.unwrap_or("none"),
        ))
    }

    /// Use the exports in effect when a queued request starts.
    pub(super) async fn run<F: Future>(self, request: F) -> F::Output {
        launch_environment::scope(self.0.scope(request)).await
    }
}
