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

pub fn take_preference(
    key: &str,
    replacement: &mut Option<std::collections::HashMap<String, String>>,
    patch: &mut Option<std::collections::HashMap<String, String>>,
) -> bool {
    fn take(
        map: &mut Option<std::collections::HashMap<String, String>>,
        key: &str,
    ) -> Option<String> {
        let values = map.as_mut()?;
        let value = values.remove(key)?;
        if values.is_empty() {
            *map = None;
        }
        Some(value)
    }
    let replacement = take(replacement, key);
    enabled(take(patch, key).as_deref(), replacement.as_deref())
}
