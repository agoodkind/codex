use super::Variables;
use super::scrub;
use std::sync::Mutex;
use std::sync::MutexGuard;

static LAUNCH: Mutex<Option<std::io::Result<Variables>>> = Mutex::new(None);

fn lock_launch() -> MutexGuard<'static, Option<std::io::Result<Variables>>> {
    LAUNCH
        .lock()
        .unwrap_or_else(|err| panic!("launch environment lock: {err:?}"))
}

pub(super) fn exported() -> Variables {
    std::env::vars_os()
        .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

/// Capture exports before dotenv or temporary PATH changes.
pub fn capture_launch() {
    let mut vars = std::env::vars_os()
        .map(|(key, value)| {
            let invalid = |_| std::io::Error::other("Cannot synchronize non-UTF-8 shell exports");
            Ok((
                key.into_string().map_err(invalid)?,
                value.into_string().map_err(invalid)?,
            ))
        })
        .collect::<std::io::Result<Variables>>();
    if let Ok(exports) = &mut vars {
        scrub(exports);
    }
    *lock_launch() = Some(vars);
}

/// Only a new invocation may publish. A reconnect cannot replay old exports.
pub fn take_launch() -> std::io::Result<Option<Variables>> {
    lock_launch().take().transpose()
}
