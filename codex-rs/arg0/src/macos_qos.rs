//! [ag] Set the managed app server's scheduling priority before Tokio starts its workers.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use tokio::runtime::Builder;

// Darwin defines this value in <sys/qos.h>.
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
}

fn set_interactive() -> io::Result<()> {
    // SAFETY: This Darwin call changes only the calling thread and accepts relative priority 0.
    match unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) } {
        0 => Ok(()),
        code => Err(io::Error::from_raw_os_error(code)),
    }
}

pub(super) fn configure(
    builder: &mut Builder,
    mut args: impl Iterator<Item = OsString>,
) -> io::Result<()> {
    let Some(program) = args.next() else {
        return Ok(());
    };
    if !Path::new(&program).ends_with("codex-app-server")
        && !args.next().is_some_and(|command| command == "app-server")
    {
        return Ok(());
    }
    if args
        .take_while(|arg| arg != "--" && arg != "daemon")
        .any(|arg| arg == "--managed-daemon")
    {
        set_interactive()?;
        builder.on_thread_start(|| {
            if let Err(error) = set_interactive() {
                eprintln!("Codex could not set interactive worker priority: {error}");
            }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
