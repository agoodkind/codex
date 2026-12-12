use super::*;
use flate2::Compression;
use flate2::write::GzEncoder;
use pretty_assertions::assert_eq;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use std::cell::Cell;
use std::io::Write;
use std::os::unix::fs::symlink;

fn now() -> DateTime<Utc> {
    "2026-12-11T12:00:00Z".parse().unwrap()
}

fn metadata_for(url: &str, state: &str, payload: &[u8]) -> Result<Vec<u8>> {
    if url == UPSTREAM {
        return Ok(b"https://github.com/openai/codex/releases/tag/rust-v0.177.3".to_vec());
    }
    if url == STATUS {
        return Ok(serde_json::to_vec(&json!({
            "upstream":"0.177.3",
            "state": state,
            "updated_at":now(),
            "detail":"Signing failed.",
            "url":"https://github.com/agoodkind/codex/actions/runs/10"
        }))?);
    }
    assert_eq!(url, format!("{RELEASES}/latest/download/manifest.json"));
    Ok(serde_json::to_vec(&json!({
        "upstream":"0.177.3",
        "revision":10,
        "tag":"v0.177.3+ag.10",
        "sha256":format!("{:x}",Sha256::digest(payload))
    }))?)
}

fn package(malicious: Option<tar::EntryType>) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for path in [
        "./bin/codex",
        "bin/codex-exec-server",
        "bin/codex-code-mode-host",
        "codex-path/rg",
        "codex-package.json",
        "codex-resources/voice/bin/codex-voice-host",
        "codex-resources/voice/lib/libffi.8.dylib",
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_mode(if path.ends_with("json") || path.ends_with("dylib") {
            0o644
        } else {
            0o755
        });
        header.set_size(3);
        header.set_path(path).unwrap();
        header.set_cksum();
        builder.append(&header, &b"new"[..]).unwrap();
    }
    if let Some(kind) = malicious {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(kind);
        header.set_size(0);
        header.set_mode(0o644);
        if kind.is_file() {
            header.as_mut_bytes()[..7].copy_from_slice(b"../evil");
        } else {
            header.set_path("link").unwrap();
            header.set_link_name("..").unwrap();
        }
        header.set_cksum();
        builder.append(&header, std::io::empty()).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn download_bytes(url: &str, payload: &[u8]) -> Result<File> {
    assert_eq!(
        url,
        format!("{RELEASES}/download/v0.177.3+ag.10/codex-aarch64-apple-darwin.tar.gz")
    );
    let mut file = tempfile::tempfile()?;
    file.write_all(payload)?;
    Ok(file)
}

#[test]
fn ag_installs_a_numeric_revision_once_and_preserves_previous_packages() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let old = "v0.177.3+ag.9";
    fs::create_dir_all(root.join(old).join("bin"))?;
    fs::write(root.join(old).join("bin/codex"), "old")?;
    symlink(old, root.join("current"))?;
    let payload = package(None);
    let verified = Cell::new(0);
    let health = check(
        root,
        Mode::Install,
        ("0.177.3", 9),
        now(),
        |url| metadata_for(url, "published", &payload),
        |url| download_bytes(url, &payload),
        |check| {
            match check {
                install::Check::Signature(path, signer) => {
                    let requirement = signer.requirement(Some("TESTTEAM01"))?;
                    if path.ends_with("bin/codex") {
                        assert!(requirement.contains(r#"identifier "com.agoodkind.codex.codex""#));
                        assert!(requirement.contains(r#"subject.OU] = "TESTTEAM01""#));
                    } else {
                        assert!(requirement.contains(r#"subject.OU] = "2DC432GLL2""#));
                    }
                    verified.set(verified.get() + 1);
                }
                install::Check::Version(_, expected) => {
                    assert_eq!(verified.get(), 6);
                    assert_eq!(expected, "codex-cli 0.177.3+ag.10");
                }
            }
            assert_eq!(fs::read_to_string(root.join("current/bin/codex"))?, "old");
            Ok(())
        },
    )?;
    assert_eq!(verified.get(), 6);
    assert!(
        health
            .display(now(), old, Mode::Install)
            .contains("ready for the next launch")
    );
    assert_eq!(fs::read_to_string(root.join("current/bin/codex"))?, "new");
    assert_eq!(fs::read_to_string(root.join(old).join("bin/codex"))?, "old");
    let cached: Health = serde_json::from_slice(&fs::read(root.join(CACHE))?)?;
    assert!(
        cached
            .display(now(), "v0.177.3+ag.10", Mode::Install)
            .contains("current")
    );
    assert!(
        cached
            .display(now() + Duration::hours(7), "v0.177.3+ag.10", Mode::Install)
            .contains("current")
    );
    check(
        root,
        Mode::Install,
        ("0.177.3", 10),
        now(),
        |url| metadata_for(url, "published", &payload),
        |_| panic!("downloaded twice"),
        |_| unreachable!(),
    )?;
    Ok(())
}

#[test]
fn ag_rejects_tampering_unsafe_paths_and_unsigned_helpers_before_selection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    symlink("v0.177.3+ag.9", root.join("current"))?;
    for (kind, failure) in [
        (None, "SHA-256"),
        (None, "signature"),
        (None, "version"),
        (Some(tar::EntryType::Regular), "Unsafe archive path"),
        (Some(tar::EntryType::Symlink), "link or special file"),
    ] {
        let payload = package(kind);
        let result = check(
            root,
            Mode::Install,
            ("0.177.3", 9),
            now(),
            |url| metadata_for(url, "published", &payload),
            |url| {
                if failure == "SHA-256" {
                    return download_bytes(url, b"tampered");
                }
                download_bytes(url, &payload)
            },
            |check| {
                match check {
                    install::Check::Signature(path, _) => ensure!(
                        failure != "signature" || !path.ends_with("rg"),
                        "invalid signature"
                    ),
                    install::Check::Version(_, _) => ensure!(failure != "version", "wrong version"),
                }
                Ok(())
            },
        );
        let error = result.err().context("accepted invalid archive")?;
        assert!(format!("{error:#}").contains(failure), "{error:#}");
        assert_eq!(
            fs::read_link(root.join("current"))?,
            Path::new("v0.177.3+ag.9")
        );
    }
    Ok(())
}

#[test]
fn ag_reports_integration_and_blocked_stages_without_downloading() -> Result<()> {
    let temp = tempfile::tempdir()?;
    for state in ["integrating", "blocked"] {
        let health = check(
            temp.path(),
            Mode::Install,
            ("0.177.2", 1),
            now(),
            |url| {
                assert!(url == UPSTREAM || url == STATUS);
                metadata_for(url, state, &[])
            },
            |_| panic!("unexpected download"),
            |_| unreachable!(),
        )?;
        let message = health.display(now(), "v0.177.2+ag.1", Mode::Install);
        assert!(message.contains("v0.177.2+ag.1"));
        assert!(message.contains(state));
        assert!(message.contains("/actions/runs/10"));
        let later = health.display(now() + Duration::hours(7), "v0.177.2+ag.1", Mode::Inspect);
        if state == "blocked" {
            assert!(message.contains("Signing failed."));
            assert_eq!(message, later);
        } else {
            assert!(later.contains("stale"));
            assert!(later.contains("/actions/runs/10"));
        }
    }
    Ok(())
}

#[test]
fn ag_excludes_parallel_installs_and_rejects_inconsistent_upstream() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lock = File::create(temp.path().join("update.lock"))?;
    lock.try_lock()?;
    let run = || {
        check(
            temp.path(),
            Mode::Install,
            ("0.177.3", 1),
            now(),
            |url| {
                if url == UPSTREAM {
                    return Ok(
                        b"https://github.com/openai/codex/releases/tag/rust-v0.177.4".to_vec(),
                    );
                }
                metadata_for(url, "published", &[])
            },
            |_| panic!("unexpected download"),
            |_| unreachable!(),
        )
    };
    assert!(
        run()
            .err()
            .unwrap()
            .to_string()
            .contains("Another fork update")
    );
    drop(lock);
    assert!(run().err().unwrap().to_string().contains("0.177.4"));
    Ok(())
}

#[test]
fn ag_installs_the_first_matching_release_and_keeps_the_last_check_when_offline() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let tag = "v0.177.3+ag.10";
    assert!(cached_status(root, tag, now()).0.contains("unknown"));
    let payload = package(None);
    check(
        root,
        Mode::Install,
        ("0.177.3", 10),
        now(),
        |url| metadata_for(url, "published", &payload),
        |url| download_bytes(url, &payload),
        |_| Ok(()),
    )?;
    assert!(fs::read_link(root.join("current"))?.ends_with(tag));
    let later = now() + Duration::hours(7);
    let offline = check(
        root,
        Mode::Install,
        ("0.177.3", 10),
        later,
        |_| anyhow::bail!("offline"),
        |_| unreachable!(),
        |_| unreachable!(),
    );
    assert!(offline.is_err());
    let (message, last) = cached_status(root, tag, later);
    assert!(message.contains("current"));
    assert_eq!(last, now().to_string());
    Ok(())
}

#[test]
fn ag_unmanaged_launch_reports_the_available_release_without_installing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let mode = startup_mode(root, &root.join("standalone"))?;
    let health = check(
        root,
        mode,
        ("0.177.3", 9),
        now() + Duration::days(1),
        |url| metadata_for(url, "published", &[]),
        |_| panic!("unexpected download"),
        |_| unreachable!(),
    )?;
    let message = health.display(now() + Duration::days(1), "v0.177.3+ag.9", mode);
    assert!(message.contains("v0.177.3+ag.9"));
    assert!(message.contains("v0.177.3+ag.10 is available"));
    assert!(!root.join("current").is_symlink());
    Ok(())
}

#[test]
fn ag_reinstalls_after_rollback_without_reusing_the_retained_copy() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let payload = package(None);
    let run = || {
        check(
            root,
            Mode::Install,
            ("0.177.3", 9),
            now(),
            |url| metadata_for(url, "published", &payload),
            |url| download_bytes(url, &payload),
            |_| Ok(()),
        )
    };
    run()?;
    let retained = fs::read_link(root.join("current"))?;
    let rollback = "v0.177.3+ag.9";
    fs::create_dir_all(root.join(rollback).join("bin"))?;
    fs::write(root.join(rollback).join("bin/codex"), "old")?;
    symlink(rollback, root.join("rollback"))?;
    fs::rename(root.join("rollback"), root.join("current"))?;
    assert!(startup_mode(root, &root.join(rollback).join("bin/codex"))? == Mode::Install);
    run()?;
    assert_ne!(fs::read_link(root.join("current"))?, retained);
    assert!(root.join(retained).join("bin/codex").is_file());
    assert_eq!(fs::read_to_string(root.join("current/bin/codex"))?, "new");
    Ok(())
}

#[test]
fn ag_binds_helpers_to_the_official_signing_identifiers() -> Result<()> {
    for (path, identifier) in [
        ("bin/codex-exec-server", "codex-exec-server"),
        ("bin/codex-code-mode-host", "codex-code-mode-host"),
        ("codex-path/rg", "com.openai.codex.rg"),
        (
            "codex-resources/voice/bin/codex-voice-host",
            "com.openai.codex.voice-host",
        ),
        (
            "codex-resources/voice/lib/libffi.8.dylib",
            "com.openai.codex.voice.libffi.8.dylib",
        ),
        (
            "codex-resources/voice/plugins/libgstapp.dylib",
            "com.openai.codex.voice.libgstapp.dylib",
        ),
    ] {
        let signer = install::Signer::for_path(Path::new(path))?;
        let requirement = signer.requirement(None)?;
        assert!(requirement.contains(&format!(r#"identifier "{identifier}""#)));
        assert!(requirement.contains(r#"subject.OU] = "2DC432GLL2""#));
        assert!(requirement.ends_with("and notarized"));
    }
    let fork = install::Signer::for_path(Path::new("bin/codex"))?;
    assert!(fork.requirement(None).is_err());
    assert!(fork.requirement(Some("BAD")).is_err());
    for invalid in [
        "other/bin/codex",
        "bin/other",
        "lib/other.dylib",
        "codex-resources/voice/plugins/nested/lib.dylib",
        "codex-resources/voice/lib/\".dylib",
    ] {
        assert!(install::Signer::for_path(Path::new(invalid)).is_err());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn ag_linux_rejects_real_updates_before_network_or_installation() {
    assert!(update().unwrap_err().to_string().contains("require macOS"));
    assert!(startup(|_| panic!("unexpected startup")).is_err());
}
