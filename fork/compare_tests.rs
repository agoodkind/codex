// [ag] Fail an integration pull request if any ag_ Rust test that passed on its base commit does not pass.
use std::collections::BTreeSet;
use std::env;
use std::error::Error;
use std::fs;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn passed(log: &str, source: &str) -> Result<BTreeSet<String>> {
    let mut tests = BTreeSet::new();
    let mut library = None;
    let mut count = 0;
    for line in log.lines() {
        if let Some((_, path)) = line.split_once("Running unittests src/lib.rs (") {
            library = path
                .rsplit('/')
                .next()
                .and_then(|file| file.rsplit_once('-'));
        }
        // The TUI can print before the test name. The daemon can append JSON before the newline.
        if let Some((prefix, suffix)) = line.split_once(" ... ok")
            && (suffix.is_empty() || suffix.starts_with('{'))
            && let Some((_, name)) = prefix.rsplit_once("test ")
            && name.contains("::ag_")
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
fn counts_a_pass_before_a_daemon_log_record() -> Result<()> {
    let log = r#"Running unittests src/lib.rs (target/dev-small/deps/codex_app_server_daemon-1234)
test update_loop::tests::ag_schedule ... ok{"event":"daemon_handoff"}
test result: ok. 1 passed; 0 failed
"#;
    assert_eq!(
        passed(log, "Integration PR")?,
        BTreeSet::from(["codex_app_server_daemon::update_loop::tests::ag_schedule".to_owned()])
    );
    Ok(())
}
