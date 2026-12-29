//! [ag] Restore the original task tool credentials over the private CLI restart socket.

use super::Callers;
use super::HashMap;
use super::ThreadId;

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
static LAUNCHER: std::sync::OnceLock<Callers> = std::sync::OnceLock::new();

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
static RESTORED: std::sync::Mutex<Option<HashMap<String, ThreadId>>> = std::sync::Mutex::new(None);

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn restore_callers(saved: HashMap<String, ThreadId>) -> anyhow::Result<()> {
    anyhow::ensure!(LAUNCHER.get().is_none(), "CLI task tools already started");
    *RESTORED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(saved);
    Ok(())
}

pub(super) fn callers() -> Callers {
    let callers = Callers::default();
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    if crate::cli_restart::enabled() && LAUNCHER.set(callers.clone()).is_ok() {
        let saved = RESTORED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        restore(
            &callers,
            saved.unwrap_or_default(),
            crate::cli_restart::task_tool_token(),
        );
    }
    callers
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn restore(callers: &Callers, saved: HashMap<String, ThreadId>, legacy: Option<uuid::Uuid>) {
    let mut registered = callers
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    registered.extend(saved.into_iter().map(|(token, id)| (token, Some(id))));
    if let Some(legacy) = legacy {
        registered.insert(format!("Bearer {legacy}"), None);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn saved_callers() -> HashMap<String, ThreadId> {
    LAUNCHER.get().map(snapshot).unwrap_or_default()
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn snapshot(callers: &Callers) -> HashMap<String, ThreadId> {
    callers
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .filter_map(|(token, owner)| owner.map(|id| (token.clone(), id)))
        .collect()
}

pub(super) fn bind_or_resume(
    callers: &mut HashMap<String, Option<ThreadId>>,
    thread: Option<ThreadId>,
    token: String,
) -> String {
    // An older launcher shared one credential. It cannot identify a Cloud caller.
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    if thread.is_some()
        && !callers.contains_key(&token)
        && let Some(legacy) = crate::cli_restart::task_tool_token().map(|id| format!("Bearer {id}"))
        && callers.get(&legacy) == Some(&None)
    {
        return legacy;
    }
    callers.insert(token.clone(), thread);
    token
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux", target_os = "windows")))]
mod tests;
