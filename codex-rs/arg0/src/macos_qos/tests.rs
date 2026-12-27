use super::*;
use pretty_assertions::assert_eq;

unsafe extern "C" {
    fn qos_class_self() -> u32;
}

fn priority() -> u32 {
    // SAFETY: Darwin reads the calling thread's requested quality of service.
    unsafe { qos_class_self() }
}

#[test]
fn ag_macos_daemon_workers_run_interactively() -> anyhow::Result<()> {
    for command in [
        "codex app-server --listen unix:// --managed-daemon",
        "codex app-server --remote-control --listen unix:///private/successor.sock --managed-daemon",
        "codex-app-server --listen unix:// --managed-daemon",
    ] {
        std::thread::spawn(move || -> anyhow::Result<()> {
            // Start below interactive priority even if the test runner already uses it.
            const QOS_CLASS_UTILITY: u32 = 0x11;
            // SAFETY: Only this test thread requests utility scheduling.
            assert_eq!(
                unsafe { pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0) },
                0
            );
            assert_eq!(priority(), QOS_CLASS_UTILITY);
            let mut builder = Builder::new_multi_thread();
            builder.worker_threads(2);
            configure(&mut builder, command.split_whitespace().map(OsString::from))?;
            assert_eq!(priority(), QOS_CLASS_USER_INTERACTIVE);
            let runtime = builder.build()?;
            assert_eq!(
                runtime.block_on(runtime.spawn(async { priority() }))?,
                QOS_CLASS_USER_INTERACTIVE
            );
            assert_eq!(
                runtime.block_on(runtime.spawn_blocking(priority))?,
                QOS_CLASS_USER_INTERACTIVE
            );
            Ok(())
        })
        .join()
        .expect("daemon thread panicked")?;
    }
    Ok(())
}

#[test]
fn ag_macos_other_commands_keep_their_priority() -> io::Result<()> {
    for command in [
        "codex app-server daemon pid-update-loop",
        "codex app-server --listen unix://",
        "codex exec -- --managed-daemon",
    ] {
        let mut builder = Builder::new_multi_thread();
        let original = priority();
        configure(&mut builder, command.split_whitespace().map(OsString::from))?;
        assert_eq!(priority(), original);
    }
    Ok(())
}
