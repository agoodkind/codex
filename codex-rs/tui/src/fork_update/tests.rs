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
        "bin/codex",
        "bin/codex-exec-server",
        "bin/codex-code-mode-host",
        "codex-path/rg",
        "codex-package.json",
        "codex-resources/voice/bin/codex-voice-host",
        "codex-resources/voice/lib.dylib",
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
fn installs_a_numeric_revision_once_and_preserves_previous_packages() -> Result<()> {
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
        ("0.177.3", 9),
        now(),
        |url| metadata_for(url, "published", &payload),
        |url| download_bytes(url, &payload),
        |check| {
            match check {
                install::Check::Signature(_) => verified.set(verified.get() + 1),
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
            .display(now(), old)
            .contains("ready for the next launch")
    );
    assert_eq!(fs::read_to_string(root.join("current/bin/codex"))?, "new");
    assert_eq!(fs::read_to_string(root.join(old).join("bin/codex"))?, "old");
    let cached: Health = serde_json::from_slice(&fs::read(root.join(CACHE))?)?;
    assert!(cached.display(now(), "v0.177.3+ag.10").contains("current"));
    assert!(
        cached
            .display(now() + Duration::hours(7), old)
            .contains("stale")
    );
    check(
        root,
        ("0.177.3", 10),
        now(),
        |url| metadata_for(url, "published", &payload),
        |_| panic!("downloaded twice"),
        |_| unreachable!(),
    )?;
    Ok(())
}

#[test]
fn rejects_tampering_unsafe_paths_and_unsigned_helpers_before_selection() -> Result<()> {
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
                    install::Check::Signature(path) => ensure!(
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
fn reports_integration_and_blocked_stages_without_downloading() -> Result<()> {
    let temp = tempfile::tempdir()?;
    for state in ["integrating", "blocked"] {
        let health = check(
            temp.path(),
            ("0.177.2", 1),
            now(),
            |url| metadata_for(url, state, &[]),
            |_| panic!("unexpected download"),
            |_| unreachable!(),
        )?;
        let message = health.display(now(), "v0.177.2+ag.1");
        assert!(message.contains(state));
        assert!(message.contains("/actions/runs/10"));
        if state == "blocked" {
            assert!(message.contains("Signing failed."));
        }
    }
    Ok(())
}

#[test]
fn excludes_parallel_installs_and_rejects_inconsistent_upstream() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lock = File::create(temp.path().join("update.lock"))?;
    lock.try_lock()?;
    let run = || {
        check(
            temp.path(),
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
fn installs_the_first_matching_release_and_keeps_the_last_check_when_offline() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let tag = "v0.177.3+ag.10";
    assert!(cached_status(root, tag, now()).0.contains("unknown"));
    let payload = package(None);
    check(
        root,
        ("0.177.3", 10),
        now(),
        |url| metadata_for(url, "published", &payload),
        |url| download_bytes(url, &payload),
        |_| Ok(()),
    )?;
    assert_eq!(fs::read_link(root.join("current"))?, Path::new(tag));
    let later = now() + Duration::hours(7);
    let offline = check(
        root,
        ("0.177.3", 10),
        later,
        |_| anyhow::bail!("offline"),
        |_| unreachable!(),
        |_| unreachable!(),
    );
    assert!(offline.is_err());
    let (message, last) = cached_status(root, tag, later);
    assert!(message.contains("stale"));
    assert_eq!(last, now().to_string());
    Ok(())
}
