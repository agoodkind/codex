// Availability is not proof of runtime integrity, device access, or session connectivity.
pub(super) fn package_has_runtime(package: &std::path::Path) -> bool {
    let voice = package.join("codex-resources/voice");
    let (helper, runtime) = if cfg!(target_os = "macos") {
        ("bin/codex-voice-host", "lib/libgstreamer-1.0.0.dylib")
    } else if cfg!(windows) {
        ("bin/codex-voice-host.exe", "bin/gstreamer-1.0-0.dll")
    } else {
        ("bin/codex-voice-host", "lib/libgstreamer-1.0.so.0")
    };
    voice.join(helper).is_file() && voice.join(runtime).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_availability_requires_helper_and_native_runtime() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("voice-package-{}-{unique}", std::process::id()));
        let voice = root.join("codex-resources/voice");
        std::fs::create_dir_all(voice.join("bin")).unwrap();
        std::fs::create_dir_all(voice.join("lib")).unwrap();
        assert!(!package_has_runtime(&root));
        let helper = voice.join(if cfg!(windows) {
            "bin/codex-voice-host.exe"
        } else {
            "bin/codex-voice-host"
        });
        std::fs::write(&helper, b"synthetic helper").unwrap();
        assert!(!package_has_runtime(&root));
        let runtime = voice.join(if cfg!(target_os = "macos") {
            "lib/libgstreamer-1.0.0.dylib"
        } else if cfg!(windows) {
            "bin/gstreamer-1.0-0.dll"
        } else {
            "lib/libgstreamer-1.0.so.0"
        });
        std::fs::write(&runtime, b"synthetic runtime").unwrap();
        assert!(package_has_runtime(&root));
        std::fs::remove_file(helper).unwrap();
        assert!(!package_has_runtime(&root));
        std::fs::remove_dir_all(root).unwrap();
    }
}
