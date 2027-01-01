use super::EnvironmentSnapshot;

// [ag] Each operation keeps its launch environment until it finishes.
tokio::task_local! {
    static ACTIVE: EnvironmentSnapshot;
}

pub fn snapshot() -> Option<EnvironmentSnapshot> {
    ACTIVE
        .try_with(Clone::clone)
        .ok()
        .or_else(EnvironmentSnapshot::managed_current)
}

pub fn capture_blocking<R>(operation: impl FnOnce() -> R) -> impl FnOnce() -> R {
    let environment = snapshot();
    move || match environment {
        Some(environment) => ACTIVE.sync_scope(environment, operation),
        None => operation(),
    }
}

// Capture before spawning because Tokio does not inherit task-local values.
pub fn scope<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let environment = snapshot();
    async move {
        match environment {
            Some(environment) => environment.scope(future).await,
            None => future.await,
        }
    }
}

impl EnvironmentSnapshot {
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        if self.is_managed() {
            ACTIVE.scope(self, future).await
        } else {
            future.await
        }
    }
}
