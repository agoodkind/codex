// [ag] Fail an integration pull request if any ag_ Rust test that passed on its base commit does not pass.
use std::collections::BTreeSet;
use std::env;
use std::error::Error;
use std::fs;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn is_pass(status: &str, next_line: Option<&str>) -> bool {
    // A daemon record can interrupt the test runner before it prints "ok" or the newline.
    if status == "ok" || status.starts_with(r#"ok{"timestampMs":"#) {
        return true;
    }
    // GitHub prefixes each line with a UTC timestamp. Local Cargo logs omit it.
    status.starts_with(r#"{"timestampMs":"#)
        && next_line.is_some_and(|line| line == "ok" || line.ends_with("Z ok"))
}

fn passed(log: &str, source: &str) -> Result<BTreeSet<String>> {
    let mut tests = BTreeSet::new();
    let mut library = None;
    let mut count = 0;
    let mut lines = log.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some((_, path)) = line.split_once("Running unittests src/lib.rs (")
            .or_else(|| line.split_once("Running tests/app_server.rs ("))
        {
            library = path
                .rsplit('/')
                .next()
                .and_then(|file| file.rsplit_once('-'));
        }
        // The TUI can print terminal control sequences before the test name.
        if let Some((prefix, status)) = line.rsplit_once(" ... ")
            && let Some((_, name)) = prefix.rsplit_once("test ")
            && (name.starts_with("ag_") || name.contains("::ag_"))
            && is_pass(status, lines.peek().copied())
        {
            let (crate_name, _) = library.ok_or("Cannot identify the Rust test binary")?;
            tests.insert(format!("{crate_name}::{name}"));
        }
        if let Some((_, summary)) = line.split_once("test result: ok. ") {
            let (total, _) = summary
                .split_once(" passed")
                .ok_or("Cannot read the Rust test count")?;
            count += total.parse::<usize>()?;
            library = None;
        }
    }
    if count != tests.len() {
        return Err(format!(
            "{source} reported {count} passes but listed {} distinct ag_ tests. Check the Cargo output.",
            tests.len()
        ).into());
    }
    Ok(tests)
}

#[test]
fn recognizes_fork_integration_tests() -> Result<()> {
    let log = "Running tests/app_server.rs (target/dev-small/deps/app_server-123)\ntest ag_updater_reads_the_cli_version_from_the_executable ... ok\ntest result: ok. 1 passed\n";
    assert_eq!(
        passed(log, "integration")?,
        BTreeSet::from(["app_server::ag_updater_reads_the_cli_version_from_the_executable".to_owned()])
    );
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let base = args.next().ok_or("Specify the main branch test log")?;
    let path = args.next().ok_or("Specify the integration test log")?;
    let expected = passed(&fs::read_to_string(base)?, "main")?;
    if expected.is_empty() {
        return Err("Cannot find passing ag_ tests in the main branch log.".into());
    }
    let actual = passed(&fs::read_to_string(path)?, "Integration PR")?;
    if !expected.is_subset(&actual) {
        for test in expected.difference(&actual) {
            eprintln!("The integration PR did not pass {test}");
        }
        return Err("Restore the missing fork tests before merging the upstream release.".into());
    }
    println!("All {} fork tests from main passed.", expected.len());
    Ok(())
}

#[test]
fn counts_passes_on_either_side_of_daemon_records() -> Result<()> {
    let log = r#"Running unittests src/lib.rs (target/dev-small/deps/codex_app_server_daemon-1234)
test update_loop::tests::ag_schedule ... ok{"timestampMs":1,"event":"daemon_handoff"}
test update_loop::tests::ag_retry ... {"timestampMs":2,"event":"daemon_handoff"}
2026-12-18T05:11:10.5300522Z ok
test result: ok. 2 passed; 0 failed
"#;
    assert_eq!(
        passed(log, "Integration PR")?,
        BTreeSet::from([
            "codex_app_server_daemon::update_loop::tests::ag_schedule".to_owned(),
            "codex_app_server_daemon::update_loop::tests::ag_retry".to_owned(),
        ])
    );
    Ok(())
}

#[test]
fn requires_a_pass_after_an_interrupted_test_name() {
    let log = r#"Running unittests src/lib.rs (target/dev-small/deps/codex_app_server_daemon-1234)
test update_loop::tests::ag_retry ... {"timestampMs":2,"event":"daemon_handoff"}
test update_loop::tests::ag_schedule ... ok
test result: ok. 2 passed; 0 failed
"#;
    assert!(passed(log, "main").is_err());
}
