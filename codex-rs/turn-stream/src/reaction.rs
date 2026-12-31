//! [ag] A reaction replaces only its own successful tool continuation.

#[cfg(test)]
mod tests;

pub fn enabled(patch: Option<&str>, replacement: Option<&str>) -> bool {
    patch.or(replacement) == Some("true")
}

pub fn target(enabled: bool, user: bool, client_id: Option<&str>) -> Option<&str> {
    client_id.filter(|id| enabled && user && !id.is_empty())
}

#[derive(Default)]
pub struct Response {
    outputs: usize,
    successful_call: Option<String>,
}

impl Response {
    pub fn observe(&mut self, reasoning: bool) {
        if !reasoning {
            self.outputs += 1;
        }
    }

    pub fn result(&mut self, call: Option<&str>, succeeded: bool) {
        if self.outputs == 1 && succeeded {
            self.successful_call = call.map(str::to_owned);
        }
    }

    pub fn matches(&self, requested: &str) -> bool {
        self.successful_call.as_deref() == Some(requested)
    }
}
