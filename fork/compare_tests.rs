// [ag] Require every Rust fork test that passed on the integration PR's base commit.
use std::collections::BTreeSet;
use std::env;
use std::error::Error;
use std::fs;
use std::process::Command;
use std::process::Stdio;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn gh(args: &[&str]) -> Result<String> {
    let output = Command::new("gh")
        .args(args)
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err("Cannot read the main branch test results from GitHub Actions".into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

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
        // The TUI can print terminal control sequences before the test name.
        if let Some((_, name)) = line
            .strip_suffix(" ... ok")
            .and_then(|s| s.rsplit_once("test "))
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
    let base = args.next().ok_or("Specify the PR base commit")?;
    let path = args.next().ok_or("Specify the integration test log")?;
    let run = gh(&[
        "run",
        "list",
        "--workflow",
        "fork-check.yml",
        "--branch",
        "main",
        "--event",
        "push",
        "--commit",
        &base,
        "--status",
        "success",
        "--limit",
        "1",
        "--json",
        "databaseId",
        "--jq",
        ".[0].databaseId",
    ])?;
    let id = run.trim();
    if id.parse::<u64>().is_err() {
        return Err(format!(
            "Wait for Fork tests to pass on main at {base}, then rerun this check."
        )
        .into());
    }
    let expected = passed(&gh(&["run", "view", id, "--log"])?, "main")?;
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
    println!(
        "All {} fork tests from main at {base} passed.",
        expected.len()
    );
    Ok(())
}
