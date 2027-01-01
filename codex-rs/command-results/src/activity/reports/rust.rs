use super::*;

pub(super) fn rust_tests(program: &str, exit: i32, output: &str) -> Option<Outcome> {
    let hashed = program
        .rsplit_once('-')
        .is_some_and(|(_, hash)| hash.len() == 16 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
    let mut lines = output.lines();
    let started = lines.find_map(|line| {
        let text = line.strip_prefix("running ")?;
        text.strip_suffix(" tests")
            .or_else(|| text.strip_suffix(" test"))?
            .parse::<u64>()
            .ok()
    })?;
    if hashed
        && output
            .lines()
            .any(|line| line.starts_with("fatal runtime error: stack overflow"))
    {
        return Some(status("test process stopped after a stack overflow"));
    }
    let mut reports = lines.filter_map(|l| l.strip_prefix("test result: FAILED. "));
    let report = reports.next()?;
    if reports.next().is_some() {
        return hashed.then(|| status("Rust test runs reported failures"));
    }
    let (passed, rest) = report.split_once(" passed; ")?;
    let (failed, rest) = rest.split_once(" failed;")?;
    let passed = passed.parse::<u64>().ok()?;
    let failed = failed.parse::<u64>().ok().filter(|n| *n > 0)?;
    let total = passed.checked_add(failed)?;
    if !hashed {
        // A renamed binary needs a complete, consistent libtest report.
        let (ignored, rest) = rest.trim_start().split_once(" ignored; ")?;
        let (measured, rest) = rest.split_once(" measured; ")?;
        let (filtered, _) = rest.split_once(" filtered out; finished in ")?;
        filtered.parse::<u64>().ok()?;
        if exit != 101
            || total
                .checked_add(ignored.parse().ok()?)?
                .checked_add(measured.parse().ok()?)?
                != started
        {
            return None;
        }
    }
    Some(
        status("ran")
            .name(&total.to_string())
            .text(if total == 1 { " test (" } else { " tests (" })
            .name(&passed.to_string())
            .text(" passed, ")
            .name(&failed.to_string())
            .text(" failed)"),
    )
}
