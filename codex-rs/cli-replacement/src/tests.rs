use super::*;

#[test]
fn ag_restart_retries_the_replacement_after_both_versions_reject_the_config() {
    let mut attempts = 0;
    let reopened = reopen(
        || {
            attempts += 1;
            if attempts == 1 {
                return Err("old format");
            }
            Ok("replacement")
        },
        || Err("new format"),
    );
    assert!(matches!(reopened, Ok(Reopened::Candidate("replacement"))));
    let kept = reopen(|| Err("old format"), || Ok("previous"));
    assert!(matches!(
        kept,
        Ok(Reopened::Previous("previous", "old format"))
    ));
    let failed = reopen::<(), _>(|| Err("replacement failed"), || Err("previous failed"));
    let Err(failures) = failed else {
        panic!("both versions failed")
    };
    assert_eq!(failures.candidate, "replacement failed");
    assert_eq!(failures.previous, "previous failed");
}

#[test]
fn ag_failed_version_read_does_not_consume_the_replacement() {
    let mut selection = Selection::default();
    let now = Instant::now();
    let mut inspect = |version: Result<String, &'static str>| {
        selection.inspect("new", now, || version, |_| false, || Ok(()), |_| None)
    };
    assert_eq!(inspect(Err("busy")), Err("busy"));
    assert_eq!(inspect(Ok("2".into())), Ok(true));
    assert_eq!(inspect(Err("unexpected read")), Ok(false));
    assert_eq!(selection.version(), Some("2"));
}

#[test]
fn ag_same_package_retries_only_after_a_temporary_rejection() {
    let mut selection = Selection::default();
    let now = Instant::now();
    let wait = Duration::from_secs(60);
    let mut inspect = |stamp, time, result| {
        selection.inspect(
            stamp,
            time,
            || Ok("2".to_owned()),
            |_| false,
            || result,
            |error| (*error == "configuration").then_some(wait),
        )
    };
    assert_eq!(inspect(1, now, Err("configuration")), Err("configuration"));
    assert_eq!(inspect(1, now + wait / 2, Ok(())), Ok(false));
    assert_eq!(inspect(1, now + wait, Err("signature")), Err("signature"));
    assert_eq!(inspect(1, now + wait * 2, Ok(())), Ok(false));
    assert_eq!(inspect(2, now + wait * 2, Ok(())), Ok(true));
}
