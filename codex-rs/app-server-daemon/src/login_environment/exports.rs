use std::collections::HashMap;
use std::io;

const MARKER: &[u8] = b"\0codex-login-environment\0";

pub(super) fn parse_exports(stdout: &[u8]) -> io::Result<HashMap<String, String>> {
    let invalid = || io::Error::other("Codex did not receive a complete login environment.");
    let offset = stdout
        .windows(MARKER.len())
        .position(|window| window == MARKER)
        .ok_or_else(invalid)?;
    let records = stdout[offset + MARKER.len()..]
        .strip_suffix(b"\0")
        .ok_or_else(invalid)?;
    let mut vars = HashMap::new();
    for record in records.split(|byte| *byte == 0) {
        let entry = std::str::from_utf8(record).map_err(|_| invalid())?;
        let (key, value) = entry.split_once('=').ok_or_else(invalid)?;
        if key.is_empty() {
            return Err(invalid());
        }
        vars.insert(key.to_string(), value.to_string());
    }
    Ok(vars)
}

#[cfg(test)]
mod tests {
    use super::parse_exports;
    use pretty_assertions::assert_eq;

    #[test]
    fn ag_login_environment_ignores_banners_and_preserves_exports() {
        let vars = parse_exports(
            b"welcome\n\0codex-login-environment\0PATH=/bin:/opt/bin\0EMPTY=\0VALUE=a=b\nc\0",
        )
        .unwrap();
        assert_eq!(vars.len(), 3);
        assert_eq!(vars["PATH"], "/bin:/opt/bin");
        assert_eq!(vars["EMPTY"], "");
        assert_eq!(vars["VALUE"], "a=b\nc");
    }

    #[test]
    fn ag_login_environment_rejects_partial_output_without_logging_values() {
        for output in [
            b"KEY=sensitive\0".as_slice(),
            b"\0codex-login-environment\0KEY=sensitive",
            b"\0codex-login-environment\0sensitive\0",
        ] {
            let error = parse_exports(output).unwrap_err();
            assert!(!error.to_string().contains("sensitive"));
        }
    }
}
