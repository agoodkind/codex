use std::collections::HashMap;
use std::ffi::OsStr;
use std::ffi::OsString;

pub(super) fn matches(current: &[(OsString, OsString)], launch: &HashMap<String, String>) -> bool {
    current.len() == launch.len()
        && current.iter().all(|(key, value)| {
            key.to_str()
                .and_then(|name| launch.get(name))
                .is_some_and(|expected| value == OsStr::new(expected))
        })
}

#[cfg(test)]
mod tests;
