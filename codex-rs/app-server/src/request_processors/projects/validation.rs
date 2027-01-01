use super::*;

pub(super) fn validate_name(name: String) -> Result<String, JSONRPCErrorError> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(invalid_params("project name must not be empty"));
    }
    Ok(name)
}

pub(super) fn validate_idempotency_key(key: String) -> Result<String, JSONRPCErrorError> {
    if key.trim().is_empty() {
        return Err(invalid_params("idempotencyKey must not be empty"));
    }
    if key.len() > 512 {
        return Err(invalid_params("idempotencyKey must be at most 512 bytes"));
    }
    Ok(key)
}

pub(super) fn validate_roots(
    roots: Vec<ProjectRoot>,
) -> Result<Vec<StoredProjectRoot>, JSONRPCErrorError> {
    let mut logical = HashSet::new();
    let mut canonical = HashSet::new();
    roots
        .into_iter()
        .map(|root| {
            let path = codex_utils_absolute_path::AbsolutePathBuf::from_absolute_path_checked(
                root.path.into_path_buf(),
            )
            .map_err(|error| invalid_params(format!("invalid project root: {error}")))?
            .into_path_buf();
            if !logical.insert(path.clone()) {
                return Err(invalid_params(format!(
                    "duplicate project root: {}",
                    path.display()
                )));
            }
            if let Ok(resolved) = std::fs::canonicalize(&path)
                && !canonical.insert(resolved)
            {
                return Err(invalid_params(format!(
                    "duplicate resolved project root: {}",
                    path.display()
                )));
            }
            Ok(StoredProjectRoot {
                path: path.display().to_string(),
            })
        })
        .collect()
}

pub(super) fn validate_thread_ids(
    thread_ids: Vec<String>,
) -> Result<Vec<String>, JSONRPCErrorError> {
    let mut seen = HashSet::new();
    for thread_id in &thread_ids {
        if !seen.insert(thread_id.clone()) {
            return Err(invalid_params(format!("duplicate thread id: {thread_id}")));
        }
    }
    Ok(thread_ids)
}
