//! [ag] Test release checks with independent file descriptors and a fixed clock.
use super::*;
use pretty_assertions::assert_eq;
use std::sync::Barrier;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::UNIX_EPOCH;

fn response() -> Result<Response> {
    Ok(Response::Fresh {
        body: "release".into(),
        etag: Some("\"one\"".into()),
    })
}

#[test]
fn ag_release_check_refetches_unreadable_cache() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = "manifest";
    let key = blake3::hash(url.as_bytes()).to_hex();
    fs::write(dir.path().join(format!("{key}.json")), b"{")?;
    let body = shared(
        dir.path(),
        url,
        url,
        false,
        || UNIX_EPOCH,
        |etag| {
            assert_eq!(etag, None);
            response()
        },
    )?;
    assert_eq!(body, b"release");
    let cached = shared(
        dir.path(),
        url,
        url,
        false,
        || UNIX_EPOCH,
        |_| {
            panic!("A second caller should reuse fresh release metadata.");
        },
    )?;
    assert_eq!(cached, body);
    Ok(())
}

#[test]
fn ag_terminals_and_daemon_share_one_manifest_per_minute() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let barrier = &Barrier::new(21);
    let counts = &[
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    ];
    let urls = ["manifest", "upstream", "integration"];
    std::thread::scope(|scope| {
        for id in 0..21 {
            scope.spawn(move || {
                barrier.wait();
                // The updater only requests the manifest.
                let sources = if id == 0 { &urls[..1] } else { &urls[..] };
                for (url, count) in sources.iter().zip(counts) {
                    let body = shared(
                        root,
                        url,
                        url,
                        false,
                        || UNIX_EPOCH,
                        |tag| {
                            assert_eq!(tag, None);
                            count.fetch_add(1, Ordering::Relaxed);
                            response()
                        },
                    )
                    .expect("read shared metadata");
                    assert_eq!(body, b"release");
                }
            });
        }
    });
    for count in counts {
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }
    let read = |seconds, manual, fetch: fn(Option<&str>) -> Result<Response>| {
        shared(
            root,
            "manifest",
            "manifest",
            manual,
            || UNIX_EPOCH + Duration::from_secs(seconds),
            fetch,
        )
    };
    assert_eq!(read(59, false, |_| panic!("too early"))?, b"release");
    assert_eq!(
        read(60, false, |tag| {
            assert_eq!(tag, Some("\"one\""));
            Ok(Response::Unchanged)
        })?,
        b"release"
    );
    assert_eq!(
        read(61, true, |_| Ok(Response::Fresh {
            body: "next".into(),
            etag: None
        }))?,
        b"next"
    );
    assert_eq!(
        read(62, false, |_| panic!("ignored manual check"))?,
        b"next"
    );
    Ok(())
}

#[test]
fn ag_failed_checks_share_retry_after_and_recover() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let read = |seconds, manual, fetch: fn(Option<&str>) -> Result<Response>| {
        shared(
            dir.path(),
            "manifest",
            "manifest",
            manual,
            || UNIX_EPOCH + Duration::from_secs(seconds),
            fetch,
        )
    };
    assert!(read(0, false, |_| Ok(Response::Unchanged)).is_err());
    assert!(read(1, false, |_| panic!("retried failure")).is_err());
    assert!(
        read(60, false, |_| Err(RequestFailure {
            kind: "http",
            status: Some(503),
            transient: true,
            retry_after: Some(Duration::from_secs(90)),
        }
        .into()))
        .is_err()
    );
    for manual in [true, false] {
        let failure =
            read(149, manual, |_| panic!("ignored retry-after")).expect_err("defer check");
        let request = failure
            .downcast_ref::<RequestFailure>()
            .context("missing delay")?;
        assert_eq!(request.status, Some(503));
        assert_eq!(request.retry_after, Some(Duration::from_secs(1)));
    }
    assert_eq!(read(150, false, |_| response())?, b"release");
    Ok(())
}

#[test]
fn ag_interrupted_check_releases_lock_but_preserves_attempt() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let read = |seconds, fetch: fn(Option<&str>) -> Result<Response>| {
        shared(
            dir.path(),
            "manifest",
            "manifest",
            false,
            || UNIX_EPOCH + Duration::from_secs(seconds),
            fetch,
        )
    };
    assert_eq!(read(0, |_| response())?, b"release");
    let interrupted =
        std::panic::catch_unwind(|| read(60, |_| panic!("simulate termination after reservation")));
    assert!(interrupted.is_err());
    assert!(read(119, |_| panic!("retried interrupted check")).is_err());
    assert_eq!(
        read(120, |tag| {
            assert_eq!(tag, Some("\"one\""));
            Ok(Response::Unchanged)
        })?,
        b"release"
    );
    Ok(())
}
