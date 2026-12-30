//! Count only the units that the runner reports. A Go package can contain many tests.
use super::Kind;
use super::Outcome;
use super::pattern;
use super::tools::identifier;
use super::tools::option;
use regex_lite::Regex;
use std::sync::LazyLock;

pub(super) fn detect(program: &str, args: &[&str], output: &str, exit: i32) -> Option<Outcome> {
    let js = matches!(program, "npm" | "pnpm" | "yarn" | "bun");
    let args = match (program, args) {
        (_, ["run", rest @ ..]) if js => rest,
        ("python" | "python3", ["-m", "pytest", rest @ ..]) => {
            return tests("pytest", rest, output);
        }
        ("make" | "just", _) => return target(program, args, exit),
        ("pytest", _) => return tests(program, args, output),
        _ => args,
    };
    let (op, flags) = args.split_first()?;
    if !js && !matches!(program, "cargo" | "go" | "swift") {
        return None;
    }
    if *op == "test" || (js && matches!(*op, "t" | "tst")) {
        return tests(program, flags, output);
    }
    if exit != 0
        || flags.iter().any(|a| {
            matches!(
                *a,
                "--list-tests" | "--show-bin-path" | "--if-present" | "-n" | "-h"
            )
        })
    {
        return None;
    }
    let verb = match (program, *op) {
        ("cargo", "build" | "check" | "clippy")
            if !output
                .lines()
                .any(|l| l.trim_start().starts_with("Finished ")) =>
        {
            return None;
        }
        ("go" | "swift" | "cargo", "build") => "built",
        ("cargo", "check" | "clippy") | ("go", "vet") => "checked",
        (_, "build" | "check" | "lint" | "typecheck") if js => {
            return Some(
                Outcome::new(Kind::Build, "completed")
                    .name(program)
                    .text(" script ")
                    .name(op),
            );
        }
        _ => return None,
    };
    let (unit, name) = match program {
        "cargo" => ("Cargo project", option(flags, &["--package", "-p"])),
        "swift" => ("Swift package", option(flags, &["--target", "--product"])),
        "go" => (
            "Go package",
            match flags {
                [name] if !name.starts_with('-') => Some(*name),
                _ => None,
            },
        ),
        _ => return None,
    };
    Some(
        Outcome::new(Kind::Build, verb)
            .text(unit)
            .with(" ", name.filter(|n| identifier(n))),
    )
}

fn target(program: &str, args: &[&str], exit: i32) -> Option<Outcome> {
    let [name] = args else { return None };
    if !identifier(name) || name.starts_with('-') || exit != 0 {
        return None;
    }
    let label = if program == "make" {
        "Make target "
    } else {
        "Just recipe "
    };
    Some(
        Outcome::new(Kind::Build, "completed")
            .text(label)
            .name(name),
    )
}

#[derive(Default)]
struct Counts {
    passed: usize,
    failed: usize,
    skipped: usize,
    cached: usize,
    expected_failures: usize,
    unexpected_passes: usize,
}

impl Counts {
    fn result(&self, packages: bool, name: Option<&str>) -> Option<Outcome> {
        let total = self
            .passed
            .checked_add(self.failed)?
            .checked_add(self.expected_failures)?
            .checked_add(self.unexpected_passes)?;
        if total == 0 && self.cached == 0 && self.skipped == 0 {
            return None;
        }
        if total == 0 && self.cached > 0 {
            let unit = if self.cached == 1 {
                " package"
            } else {
                " packages"
            };
            return Some(
                Outcome::new(Kind::Check, "used cached test results for")
                    .name(&self.cached.to_string())
                    .text(unit),
            );
        }
        let details = [
            (self.passed, "passed"),
            (self.failed, "failed"),
            (self.skipped, "skipped"),
            (self.expected_failures, "expected failures"),
            (self.unexpected_passes, "unexpected passes"),
            (self.cached, "cached"),
        ]
        .into_iter()
        .filter(|(count, _)| *count != 0)
        .map(|(n, label)| format!("{n} {label}"))
        .collect::<Vec<_>>();
        let (verb, unit) = match (packages, total) {
            (true, 1) => ("tested", " package"),
            (true, _) => ("tested", " packages"),
            (false, 1) => ("ran", " test"),
            (false, _) => ("ran", " tests"),
        };
        Some(
            Outcome::new(Kind::Check, verb)
                .name(&total.to_string())
                .text(unit)
                .with(" in ", name)
                .text(" (")
                .name(&details.join(", "))
                .text(")"),
        )
    }
}

static COUNT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b([0-9]+) (passed|failed|skipped|ignored|pending|todo|pass|fail|skip|xfailed|xpassed)\b",
    )
});
static SWIFT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^Executed ([0-9]+) tests?, (?:with ([0-9]+) tests? skipped and )?(?:with )?([0-9]+) failures?",
    )
});
static SWIFT_TESTING: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^Test run with ([0-9]+) tests?(?: in [0-9]+ suites?)? passed"));

fn tests(program: &str, flags: &[&str], output: &str) -> Option<Outcome> {
    if flags.iter().any(|s| {
        matches!(
            *s,
            "--no-run" | "--list" | "--collect-only" | "-c" | "--if-present"
        )
    }) {
        return None;
    }
    let mut counts = Counts::default();
    let mut target = None;
    let mut node_summary = false;
    if program == "cargo"
        && flags
            .iter()
            .filter(|s| matches!(**s, "--package" | "-p") || s.starts_with("--package="))
            .count()
            == 1
    {
        target = option(flags, &["-p", "--package"]).filter(|n| identifier(n));
    }
    for line in output.lines().map(str::trim) {
        match program {
            "go" => {
                if line.starts_with("ok \t") || line.starts_with("ok  ") || line.starts_with("ok\t")
                {
                    if line.ends_with("(cached)") {
                        counts.cached += 1;
                    } else {
                        counts.passed += 1;
                    }
                } else if line.starts_with("FAIL\t") && !line.contains("[build failed]") {
                    counts.failed += 1;
                }
                continue;
            }
            "swift" => {
                if let Some(c) = SWIFT.captures(line) {
                    let total: usize = c[1].parse().ok()?;
                    counts.failed = c[3].parse().ok()?;
                    counts.skipped = c
                        .get(2)
                        .map(|m| m.as_str().parse())
                        .transpose()
                        .ok()?
                        .unwrap_or(0);
                    counts.passed = total
                        .checked_sub(counts.failed)?
                        .checked_sub(counts.skipped)?;
                } else if let Some(c) = SWIFT_TESTING.captures(line.trim_start_matches("✔ ")) {
                    counts.passed = counts.passed.checked_add(c[1].parse().ok()?)?;
                }
                continue;
            }
            "cargo"
                if !line.starts_with("test result: ok.")
                    && !line.starts_with("test result: FAILED.") =>
            {
                continue;
            }
            "pytest" => {
                if !line.contains(" in ")
                    || !line
                        .trim_start_matches(['=', ' '])
                        .starts_with(|c: char| c.is_ascii_digit())
                {
                    continue;
                }
                counts = Counts::default();
            }
            "cargo" => {}
            _ => {
                if let Some(summary) = line.strip_prefix("# ") {
                    if let Some((key, n)) = summary.split_once(' ') {
                        match key {
                            "pass" => counts.passed = n.parse().ok()?,
                            "fail" => counts.failed = n.parse().ok()?,
                            "skipped" => counts.skipped = n.parse().ok()?,
                            _ => {}
                        }
                    }
                    continue;
                }
                if line.starts_with("Tests:") || line.split_whitespace().next() == Some("Tests") {
                    counts = Counts::default();
                    node_summary = true;
                } else if program != "bun"
                    || node_summary
                    || ![" pass", " fail", " skip"]
                        .iter()
                        .any(|s| line.ends_with(s))
                {
                    continue;
                }
            }
        }
        for c in COUNT.captures_iter(line) {
            let n: usize = c[1].parse().ok()?;
            let count = match &c[2] {
                "xpassed" => &mut counts.unexpected_passes,
                "xfailed" => &mut counts.expected_failures,
                "passed" | "pass" => &mut counts.passed,
                "failed" | "fail" => &mut counts.failed,
                _ => &mut counts.skipped,
            };
            *count = count.checked_add(n)?;
        }
    }
    counts.result(program == "go", target)
}
