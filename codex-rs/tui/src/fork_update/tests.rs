// [ag] Check fork installation, cleanup, and startup status.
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
    if url.starts_with(TAG_PREFIX) {
        return Ok(br#"released this <relative-time datetime="2026-12-11T11:00:00Z">"#.to_vec());
    }
    if url == format!("{RELEASES}/tag/v0.177.3%2Bag.10") {
        return Ok(br#"released this <relative-time datetime="2026-12-11T12:00:00Z">"#.to_vec());
    }
    if url == STATUS {
        return Ok(serde_json::to_vec(&json!({
            "upstream":"0.177.3",
            "state": state,
            "pr": 4,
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
        "sha256":format!("{:x}",Sha256::digest(payload)), "linux": { (codex_app_server_daemon::FORK_TARGET): format!("{:x}",Sha256::digest(payload)) }
    }))?)
}

fn package(malicious: Option<tar::EntryType>) -> Vec<u8> {
    let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for path in [
        "./bin/codex",
        #[cfg(target_os = "linux")]
        "codex-resources/bwrap",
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
        let metadata = serde_json::to_vec(&json!({"version":"0.177.3+ag.10","target":codex_app_server_daemon::FORK_TARGET,"entrypoint":"bin/codex"})).unwrap();
        let contents: &[u8] = if path == "codex-package.json" {
            &metadata
        } else {
            b"new"
        };
        header.set_size(contents.len() as u64);
        header.set_path(path).unwrap();
        header.set_cksum();
        builder.append(&header, contents).unwrap();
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
        format!(
            "{RELEASES}/download/v0.177.3+ag.10/codex-{}.tar.gz",
            codex_app_server_daemon::FORK_TARGET
        )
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
                install::Check::Config(_, _) => {}
                install::Check::Version(_, expected) => {
                    assert_eq!(
                        verified.get(),
                        if cfg!(target_os = "macos") { 6 } else { 0 }
                    );
                    assert_eq!(expected, "0.177.3+ag.10");
                }
            }
            assert_eq!(fs::read_to_string(root.join("current/bin/codex"))?, "old");
            Ok(())
        },
    )?;
    assert_eq!(
        verified.get(),
        if cfg!(target_os = "macos") { 6 } else { 0 }
    );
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
        #[cfg(target_os = "macos")]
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
                    install::Check::Config(_, _) => {}
                }
                Ok(())
            },
        );
        let error = result.err().context("accepted invalid archive")?;
        let banner = failure_banner(&error, &ForkStatus::default());
        assert_eq!(
            banner.notice.message().content,
            "⚠ Could not install the next update (v0.177.3+ag.10) · See /status"
        );
        assert_eq!(banner.latest.as_deref(), Some("v0.177.3+ag.10"));
        assert!(format!("{error:#}").contains(failure), "{error:#}");
        assert_eq!(
            fs::read_link(root.join("current"))?,
            Path::new("v0.177.3+ag.9")
        );
    }
    Ok(())
}

fn select_running_cli(root: &Path, release: &str) -> Result<()> {
    let bin = root.join(release).join("bin");
    fs::create_dir_all(&bin)?;
    symlink(std::env::current_exe()?, bin.join("codex"))?;
    symlink(release, root.join("current"))?;
    Ok(())
}

#[test]
fn ag_running_cli_installs_the_published_revision_during_the_next_build() -> Result<()> {
    let payload = package(None);
    for mode in [Mode::Startup, Mode::Install] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        select_running_cli(root, "v0.177.3+ag.9")?;
        let health = check(
            root,
            mode,
            ("0.177.3", 9),
            now(),
            |url| metadata_for(url, "integrating", &payload),
            |url| download_bytes(url, &payload),
            |_| Ok(()),
        )?;
        assert_eq!(fs::read(root.join("current/bin/codex"))?, b"new".to_vec());
        assert_eq!(health.latest.as_deref(), Some("v0.177.3+ag.10"));
        assert_eq!(
            health.banner(now(), "v0.177.3+ag.9", mode).notice,
            ForkNotice::Ready("v0.177.3+ag.10".into())
        );
    }
    Ok(())
}

#[test]
fn ag_published_forks_override_older_build_reports() -> Result<()> {
    let version = |revision| format!("0.178.0+ag.{revision}");
    let running = version(5);
    let mut health = Health {
        checked: now(),
        status: serde_json::from_slice(&metadata_for(STATUS, "integrating", &[])?)?,
        latest: None,
        waiting_for: None,
        published_at: None,
        fork_published_at: None,
    };
    health.status.upstream = "0.178.0".into();
    let ready = || ForkNotice::Ready(format!("v{}", version(6)));
    for (published, building, expected, manual) in [
        (5, 5, ForkNotice::Current, "is current"),
        (5, 4, ForkNotice::Current, "is current"),
        (
            5,
            6,
            ForkNotice::BuildingRevision(Some(version(6))),
            "building 0.178.0+ag.6",
        ),
        (6, 6, ready(), "ready for the next launch"),
        (6, 7, ready(), "ready for the next launch"),
        (
            4,
            5,
            ForkNotice::Outdated,
            "Release information is out of date",
        ),
    ] {
        health.latest = Some(format!("v{}", version(published)));
        health.status.detail = format!("Building {}", version(building));
        let status = health.banner(now(), &running, Mode::Startup);
        assert_eq!(status.notice, expected);
        let output = health.display(now(), &running, Mode::Install);
        assert!(output.contains(manual), "{output}");
        if published == 6 {
            assert_eq!(
                health.banner(now(), &running, Mode::Inspect).notice,
                ForkNotice::Available(format!("v{}", version(6)))
            );
        }
    }

    health.latest = Some(format!("v{}", version(9)));
    health.status.detail = format!("Building {}", version(10));
    assert_eq!(
        health.banner(now(), &version(9), Mode::Inspect).notice,
        ForkNotice::BuildingRevision(Some(version(10)))
    );
    health.latest = Some(format!("v{}", version(10)));
    health.status.detail = format!("Building {}", version(9));
    let complete = health.banner(now() + Duration::hours(7), &version(10), Mode::Inspect);
    assert_eq!(complete.notice, ForkNotice::Current);
    assert_eq!(complete.workflow, None);
    Ok(())
}

#[test]
fn ag_reports_integration_and_blocked_stages_without_downloading() -> Result<()> {
    let temp = tempfile::tempdir()?;
    select_running_cli(temp.path(), "v0.177.3+ag.10")?;
    for state in ["integrating", "blocked"] {
        let health = check(
            temp.path(),
            Mode::Install,
            ("0.177.3", 10),
            now(),
            |url| metadata_for(url, state, &[]),
            |_| panic!("unexpected download"),
            |_| unreachable!(),
        )?;
        let message = health.display(now(), "v0.177.3+ag.10", Mode::Install);
        assert!(message.contains("v0.177.3+ag.10"));
        assert!(message.contains(state));
        assert!(message.contains("/actions/runs/10"));
        let later = health.display(now() + Duration::hours(7), "v0.177.3+ag.10", Mode::Inspect);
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
fn ag_fork_publication_tracks_the_exact_tag_independently_of_openai() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let run = |revision| {
        check(
            temp.path(),
            Mode::Inspect,
            ("0.177.3", 1),
            now(),
            |url| {
                if revision == 11 {
                    assert!(!url.starts_with(TAG_PREFIX));
                    if url.ends_with("manifest.json") {
                        return Ok(serde_json::to_vec(
                            &json!({"upstream":"0.177.3", "revision":11,"tag":"v0.177.3+ag.11","sha256":"a".repeat(64),"linux":{(codex_app_server_daemon::FORK_TARGET):"a".repeat(64)}}),
                        )?);
                    }
                    if url == format!("{RELEASES}/tag/v0.177.3%2Bag.11") {
                        return Ok(
                            br#"released this <relative-time datetime="2026-12-11T13:00:00Z">"#
                                .to_vec(),
                        );
                    }
                }
                metadata_for(url, "published", &[])
            },
            |_| unreachable!(),
            |_| unreachable!(),
        )
    };
    let first = run(10)?;
    let second = run(11)?;
    assert_eq!(first.published_at, Some(now() - Duration::hours(1)));
    assert_eq!(second.published_at, first.published_at);
    assert_eq!(first.fork_published_at, Some(now()));
    assert_eq!(second.fork_published_at, Some(now() + Duration::hours(1)));
    Ok(())
}

#[test]
fn ag_releases_the_update_lock_with_an_inherited_file_open() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let lock = UpdateLock::acquire(temp.path())?;
    let _inherited = lock.0.try_clone()?;
    assert!(UpdateLock::acquire(temp.path()).is_err());
    drop(lock);
    let _next = UpdateLock::acquire(temp.path())?;
    Ok(())
}

#[test]
fn ag_excludes_parallel_installs_and_reports_waiting_before_integration() -> Result<()> {
    let temp = tempfile::tempdir()?;
    select_running_cli(temp.path(), "v0.177.3+ag.10")?;
    let lock = UpdateLock::acquire(temp.path())?;
    let run = || {
        check(
            temp.path(),
            Mode::Install,
            ("0.177.3", 10),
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
    let busy = run().err().unwrap();
    assert!(busy.to_string().contains("Another fork update"));
    drop(lock);
    let health = run()?;
    let status = health.banner(now(), "v0.177.3+ag.10", Mode::Startup);
    assert_eq!(status.upstream.as_deref(), Some("0.177.4"));
    assert_eq!(status.latest.as_deref(), Some("v0.177.3+ag.10"));
    assert_eq!(
        status.published,
        Some(publication::local_time(now() - Duration::hours(1)))
    );
    assert_eq!(status.checked, Some(publication::local_time(now())));
    assert_eq!(status.link, None);
    assert_eq!(status.workflow, None);
    let offline = failure_banner(&busy, &status);
    assert_eq!(
        offline.notice.message().content,
        "Could not check for updates. Another fork update may be running"
    );
    assert_eq!(offline.checked, status.checked);
    assert_eq!(offline.latest, status.latest);
    let mut title = crate::history_cell::SessionHeaderHistoryCell::new(
        String::new(),
        None,
        PathBuf::new(),
        "0.177.3+ag.10",
    );
    title.fork_status = Some(Arc::new(RwLock::new(status)));
    use crate::history_cell::HistoryCell;
    let lines = title.display_lines(110);
    assert_eq!(lines[1].to_string(), "  >_ OpenAI Codex (v0.177.3+ag.10)");
    assert_eq!(
        lines[2].to_string(),
        "     The next update (v0.177.4) is waiting for automatic integration"
    );
    Ok(())
}

#[test]
fn ag_prunes_only_idle_older_fork_packages_after_selection() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let create = |name: &str, revision: u64, version: &str| -> Result<PathBuf> {
        let package = root.join(name).join(format!("v0.177.3+ag.{revision}"));
        for relative in install::REQUIRED {
            let path = package.join(relative);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, "binary")?;
        }
        fs::write(
            package.join("codex-package.json"),
            serde_json::to_vec(&json!({
                "version": version, "target": codex_app_server_daemon::FORK_TARGET, "entrypoint": "bin/codex"
            }))?,
        )?;
        Ok(package)
    };
    let selected = create("package-AbC123", 10, "0.177.3+ag.10")?;
    let idle = create("package-XYZ789", 9, "0.177.3+ag.9")?;
    let active = create("package-mno321", 8, "0.177.3")?;
    let mismatched = create("package-ABC456", 7, "0.177.3+ag.6")?;
    let newer = create("package-DEF456", 11, "0.177.3+ag.11")?;
    let unrelated = create("standalone", 1, "0.177.3")?;
    let incomplete = create("package-BCd456", 3, "0.177.3")?;
    fs::remove_file(incomplete.join("codex-package.json"))?;
    symlink(&selected, root.join("current"))?;
    let running = ("0.177.3", 10);
    assert!(startup_mode(&root, &active.join("bin/codex"))? == Mode::Inspect);
    assert!(startup_mode(&root, &selected.join("bin/codex"))? == Mode::Startup);
    assert!(prune::obsolete(&root, running, |_| Ok(false)).is_err());
    assert!(idle.exists());
    let current = selected.join("bin/codex");
    prune::obsolete(&root, running, |file| {
        Ok(file == current || file == active.join("codex-path/rg"))
    })?;
    assert!(!idle.exists());
    assert!(active.exists());
    prune::obsolete(&root, running, |file| Ok(file == current))?;
    assert!(!active.exists());
    assert!(mismatched.exists());
    assert_eq!(root.join("current").canonicalize()?, selected);
    assert!(newer.exists());
    assert!(unrelated.exists());
    assert!(incomplete.exists());
    Ok(())
}

#[test]
fn ag_session_header_refreshes_the_status_and_links_the_pull_request() -> Result<()> {
    use crate::history_cell::HistoryCell;
    use crate::history_cell::SessionHeaderHistoryCell;
    use std::sync::Arc;
    use std::sync::RwLock;

    let mut health = Health {
        checked: now(),
        status: serde_json::from_slice(&metadata_for(STATUS, "integrating", &[])?)?,
        latest: None,
        waiting_for: None,
        published_at: None,
        fork_published_at: None,
    };
    let running = "v0.177.3+ag.1";
    let banner = Arc::new(RwLock::new(health.banner(now(), running, Mode::Startup)));
    let mut header =
        SessionHeaderHistoryCell::new("model".to_owned(), None, PathBuf::new(), "0.177.3+ag.1");
    header.fork_status = Some(Arc::clone(&banner));
    // [ag] A retained header must follow the current server even if the build check changes.
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let sender = crate::app_event_sender::AppEventSender::new(tx);
    let owner = crate::backend_id::BackendId::new();
    let thread = owner.thread(codex_protocol::ThreadId::new());
    header.update_status = Some(sender.header_update_status(thread));
    // [ag] A restart notice replaces the build links until the client clears it.
    let notice = "Codex will restart after this turn.";
    assert!(set_restart_notice(Some(notice.into())));
    assert!(!set_restart_notice(Some(notice.into())));
    let temporary = &header.display_hyperlink_lines(100)[2];
    assert_eq!(temporary.line.to_string().trim(), notice);
    assert!(temporary.hyperlinks.is_empty());
    sender.set_daemon_updating(owner, true);
    assert!(
        !header
            .transcript_hyperlink_lines(100)
            .iter()
            .any(|line| line.line.to_string().contains(notice))
    );
    assert!(set_restart_notice(None));
    assert!(!set_restart_notice(None));
    assert!(
        !header
            .display_lines(100)
            .iter()
            .any(|line| line.to_string().contains("building"))
    );
    sender.set_daemon_updating(owner, false);
    let before = header.display_hyperlink_lines(100);
    assert_eq!(
        before[2].line.to_string(),
        "     GitHub is building the next update"
    );
    let releases = "https://github.com/agoodkind/codex/actions/workflows/fork-release.yml?query=branch%3Amain+event%3Apush";
    let run = &before[2].hyperlinks[0];
    assert_eq!(&before[2].line.to_string()[run.columns.clone()], "update");
    assert_eq!(run.terminal_destination().as_deref(), Some(releases));
    assert_eq!(run.interaction_destination().as_deref(), Some(releases));
    health.status.upstream = "0.178.0".into();
    health.status.integration_pr = Some(12);
    let workflow = std::mem::replace(
        &mut health.status.url,
        "https://github.com/agoodkind/codex/pull/12".into(),
    );
    *banner.write().unwrap() = health.banner(now(), running, Mode::Startup);
    let testing = &header.display_hyperlink_lines(100)[2];
    assert_eq!(
        testing.line.to_string(),
        "     GitHub is testing the next update (v0.178.0)"
    );
    assert_eq!(testing.hyperlinks[0].destination, health.status.url);
    assert_eq!(
        &testing.line.to_string()[testing.hyperlinks[0].columns.clone()],
        "v0.178.0"
    );

    health.status.url = workflow;
    *banner.write().unwrap() = health.banner(now(), running, Mode::Startup);
    for lines in [
        header.display_hyperlink_lines(100),
        header.transcript_hyperlink_lines(100),
    ] {
        assert_eq!(
            lines[1].line.to_string(),
            "  >_ OpenAI Codex (v0.177.3+ag.1)"
        );
        let notice = &lines[2];
        assert_eq!(
            notice.line.to_string(),
            "     GitHub is building the next update (v0.178.0)"
        );
        let run = &notice.hyperlinks[0];
        assert_eq!(run.destination, releases);
        assert_eq!(&notice.line.to_string()[run.columns.clone()], "update");
        let link = &notice.hyperlinks[1];
        assert_eq!(
            link.destination,
            "https://github.com/agoodkind/codex/pull/12"
        );
        assert_eq!(&notice.line.to_string()[link.columns.clone()], "v0.178.0");
    }
    for lines in [
        header.display_hyperlink_lines(32),
        header.transcript_hyperlink_lines(32),
    ] {
        let labels = lines
            .iter()
            .flat_map(|line| {
                line.hyperlinks.iter().map(move |link| {
                    (
                        line.line.to_string()[link.columns.clone()].to_owned(),
                        link.destination.as_str(),
                    )
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            labels,
            [
                ("update".to_owned(), releases),
                (
                    "v0.178.0".to_owned(),
                    "https://github.com/agoodkind/codex/pull/12"
                ),
            ]
        );
    }
    *banner.write().unwrap() = health.banner(now() + Duration::hours(7), running, Mode::Startup);
    let check_workflow = |expected: &str, workflow: &str| {
        for lines in [
            header.display_hyperlink_lines(100),
            header.transcript_hyperlink_lines(100),
        ] {
            let notice = &lines[2];
            assert_eq!(notice.line.to_string(), expected);
            let start = ratatui::text::Line::from(expected.split_once("update").unwrap().0).width();
            let link = &notice.hyperlinks[0];
            assert_eq!(link.columns, start..start + "update".len());
            assert_eq!(link.destination, workflow);
        }
    };
    check_workflow(
        "     ⚠ The next update has not progressed in 6 hours",
        &health.status.url,
    );
    health.status.state = State::Blocked;
    *banner.write().unwrap() = health.banner(now(), running, Mode::Startup);
    check_workflow(
        "     ⚠ GitHub failed to prepare the next update (v0.178.0)",
        &health.status.url,
    );
    assert_eq!(
        header.display_hyperlink_lines(100)[2].hyperlinks[1].destination,
        "https://github.com/agoodkind/codex/pull/12"
    );

    health.status.state = State::Published;
    health.latest = Some("v0.178.0+ag.1".into());
    *banner.write().unwrap() = health.banner(now(), running, Mode::Startup);
    let ready = header.display_hyperlink_lines(100);
    assert_eq!(
        ready[2].line.to_string(),
        "     ✓ Next update installed (v0.178.0+ag.1) · Applies on next launch"
    );
    assert!(ready[2].hyperlinks.is_empty());
    let older = health.banner(now(), "v0.178.0+ag.2", Mode::Inspect);
    assert_eq!(older.notice, ForkNotice::Outdated);
    Ok(())
}

#[test]
fn ag_rejected_config_keeps_the_current_cli_and_stops_repeat_downloads() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let current = root.join("package-old/v0.177.3+ag.9");
    fs::create_dir_all(current.join("bin"))?;
    fs::write(current.join("bin/codex"), "old")?;
    symlink("package-old/v0.177.3+ag.9", root.join("current"))?;
    let rejected: install::ConfigRejected = serde_json::from_value(json!({
        "version":"0.177.3+ag.10", "reason":"Replace old with new."
    }))?;
    let payload = package(None);
    let downloads = Cell::new(0);
    let accepts = Cell::new(false);
    let install_update = |mode| {
        // A Startup check requires the test process to be the selected CLI.
        check_locked(
            root,
            mode,
            ("0.177.3", 9),
            now(),
            |url| metadata_for(url, "published", &payload),
            |url| {
                downloads.set(downloads.get() + 1);
                download_bytes(url, &payload)
            },
            |check| {
                if matches!(check, install::Check::Config(_, _)) && !accepts.get() {
                    return Err(rejected.clone().into());
                }
                Ok(())
            },
        )
    };
    let error = install_update(Mode::Install)
        .err()
        .context("installed a release that rejects the config")?;
    assert_eq!(
        failure_banner(&error, &ForkStatus::default())
            .notice
            .message()
            .content,
        "⚠ Update waiting. Codex 0.177.3+ag.10 cannot load your configuration. Replace old with new."
    );
    assert_eq!(
        fs::read_link(root.join("current"))?,
        Path::new("package-old/v0.177.3+ag.9")
    );
    assert!(!root.join("failed-restart-version").exists());
    assert_eq!(downloads.get(), 1);
    let home = codex_utils_home_dir::find_codex_home()?;
    assert_eq!(
        install::recorded_rejection(root, &home, "0.177.3+ag.10", std::time::SystemTime::now())?,
        Some(rejected.clone())
    );
    accepts.set(true);
    install_update(Mode::Install)?;
    assert!(fs::read_link(root.join("current"))?.ends_with("v0.177.3+ag.10"));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn ag_update_by_another_installer_is_not_an_install_failure() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().join("packages/agoodkind");
    let daemon = root.with_file_name("app-server-daemon");
    fs::create_dir_all(&daemon)?;
    select_running_cli(&root, "v0.177.3+ag.9")?;
    let lock = File::create(daemon.join("fork-update.lock"))?;
    lock.lock()?;
    let payload = package(None);
    let install_update = |mode| {
        check(
            &root,
            mode,
            ("0.177.3", 9),
            now(),
            |url| metadata_for(url, "published", &payload),
            |url| download_bytes(url, &payload),
            |_| Ok(()),
        )
    };
    let health = install_update(Mode::Startup)?;
    assert_eq!(health.latest.as_deref(), Some("v0.177.3+ag.10"));
    let error = install_update(Mode::Install)
        .err()
        .context("reported success for an update that another process owns")?;
    assert_eq!(
        error.to_string(),
        "Another Codex update is running. Retry after it finishes."
    );
    assert_eq!(
        fs::read_link(root.join("current"))?,
        Path::new("v0.177.3+ag.9")
    );
    Ok(())
}
