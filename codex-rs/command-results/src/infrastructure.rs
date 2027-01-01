//! Keep plans, applied changes, and individual resource confirmations distinct.
use super::Kind;
use super::Outcome;
use super::pattern;
use super::tools::identifier;
use super::tools::operands;
use super::tools::option;
use regex_lite::Regex;
use std::sync::LazyLock;

pub(super) fn detect(program: &str, args: &[&str], output: &str, exit: i32) -> Vec<Outcome> {
    match program {
        "docker" if exit == 0 => docker(args, output),
        "kubectl" => kubernetes(args, output),
        "tofu" | "terraform" => infrastructure(args, output).into_iter().collect(),
        _ => Vec::new(),
    }
}

mod docker; // [ag]
use docker::docker;

mod kubernetes; // [ag]
use kubernetes::kubernetes;

static PLAN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^Plan: ([0-9]+) to add, ([0-9]+) to change, ([0-9]+) to destroy\.$")
});
static APPLY: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^Apply complete! Resources: ([0-9]+) added, ([0-9]+) changed, ([0-9]+) destroyed\.$")
});
static DESTROY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^Destroy complete! Resources: ([0-9]+) destroyed\.$"));

mod terraform; // [ag]
use terraform::infrastructure;
