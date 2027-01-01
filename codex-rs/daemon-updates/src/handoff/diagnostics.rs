use serde::Deserialize;
use serde::Serialize;

#[derive(Default, Deserialize, Serialize)]
pub struct Failures {
    first_failure: Option<String>,
    last_failure: Option<String>,
    #[serde(default)]
    repeated_failures: u64,
}

impl Failures {
    pub fn first(&self) -> Option<&str> {
        self.first_failure.as_deref()
    }

    pub fn last(&self) -> Option<&str> {
        self.last_failure.as_deref()
    }

    pub fn repeated(&self) -> u64 {
        self.repeated_failures
    }

    /// Tell the journal whether it should persist the newly observed failure.
    pub fn record(&mut self, operation: &str, error: &anyhow::Error) -> bool {
        // Only record a fixed operation and typed errors. A protocol error may include child output.
        let kind = error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind);
        let reason = match kind {
            Some(kind) => format!("{operation} ({kind:?})"),
            None => operation.to_owned(),
        };
        if self.last_failure.as_ref() == Some(&reason) {
            self.repeated_failures = self.repeated_failures.saturating_add(1);
            return false;
        }
        self.last_failure = Some(reason);
        if self.first_failure.is_none() {
            self.first_failure.clone_from(&self.last_failure);
        }
        true
    }
}
