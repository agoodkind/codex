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

fn docker(args: &[&str], output: &str) -> Vec<Outcome> {
    let args = match args {
        ["container", rest @ ..] => rest,
        ["image" | "buildx", "build", ..] => &args[1..],
        _ => args,
    };
    let mut results = Vec::new();
    match args {
        ["build", flags @ ..] if !flags.contains(&"--check") => {
            let tag = option(flags, &["-t", "--tag"]);
            for line in output.lines() {
                let Some(name) = line.strip_prefix("Successfully tagged ").or_else(|| {
                    line.split_once(" naming to ")
                        .map(|(_, s)| s.trim_end_matches(" done"))
                }) else {
                    continue;
                };
                let name = tag
                    .filter(|tag| {
                        name.strip_prefix("docker.io/library/")
                            .or_else(|| name.strip_prefix("docker.io/"))
                            .unwrap_or(name)
                            .trim_end_matches(":latest")
                            == tag.trim_end_matches(":latest")
                    })
                    .unwrap_or(name);
                if identifier(name) {
                    let result = Outcome::new(Kind::Resource, "built Docker image").name(name);
                    if !results.contains(&result) {
                        results.push(result);
                    }
                }
            }
        }
        ["run" | "create", flags @ ..] => {
            let Some(id) = output
                .lines()
                .last()
                .filter(|l| l.len() == 64 && l.bytes().all(|c| c.is_ascii_hexdigit()))
            else {
                return results;
            };
            if args[0] == "run" && !flags.iter().any(|a| matches!(*a, "-d" | "--detach")) {
                return results;
            }
            let name = option(flags, &["--name"])
                .filter(|s| identifier(s))
                .unwrap_or(&id[..12]);
            let verb = if args[0] == "create" {
                "created Docker container"
            } else {
                "started Docker container"
            };
            results.push(Outcome::new(Kind::Resource, verb).name(name));
        }
        [op @ ("stop" | "start" | "restart" | "rm"), flags @ ..] => {
            let verb = match *op {
                "stop" => "stopped Docker container",
                "start" => "started Docker container",
                "restart" => "restarted Docker container",
                _ => "removed Docker container",
            };
            for name in output
                .lines()
                .map(str::trim)
                .filter(|s| flags.contains(s) && identifier(s))
            {
                results.push(Outcome::new(Kind::Resource, verb).name(name));
            }
        }
        _ => {}
    }
    results
}

fn kubernetes(args: &[&str], output: &str) -> Vec<Outcome> {
    let words = operands(
        args,
        &[
            "-n",
            "--namespace",
            "--context",
            "--kubeconfig",
            "--cluster",
        ],
    );
    if !matches!(
        words.first(),
        Some(&("apply" | "create" | "delete" | "patch" | "replace" | "scale" | "rollout"))
    ) {
        return Vec::new();
    }
    let namespace = option(args, &["-n", "--namespace"]).filter(|s| identifier(s));
    let mut results = Vec::new();
    for line in output.lines() {
        let Some((resource, action)) = line.trim().rsplit_once(' ') else {
            continue;
        };
        let Some((kind, name)) = resource.split_once('/').or_else(|| {
            resource
                .split_once(' ')
                .and_then(|(kind, name)| Some((kind, name.strip_prefix('"')?.strip_suffix('"')?)))
        }) else {
            continue;
        };
        let verb = match action {
            "created" => "created",
            "configured" | "patched" | "serverside-applied" => "updated",
            "deleted" => "deleted",
            "replaced" => "replaced",
            "scaled" => "scaled",
            "restarted" => "restarted",
            _ => continue,
        };
        if identifier(kind) && identifier(name) {
            let kind = kind.strip_suffix(".apps").unwrap_or(kind);
            let scope = match kind {
                "namespace"
                | "node"
                | "persistentvolume"
                | "clusterrole"
                | "customresourcedefinition.apiextensions.k8s.io" => None,
                _ => namespace,
            };
            results.push(
                Outcome::new(Kind::Resource, verb)
                    .name(kind)
                    .text(" ")
                    .name(name)
                    .with(" in namespace ", scope),
            );
        }
    }
    results
}

static PLAN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^Plan: ([0-9]+) to add, ([0-9]+) to change, ([0-9]+) to destroy\.$")
});
static APPLY: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^Apply complete! Resources: ([0-9]+) added, ([0-9]+) changed, ([0-9]+) destroyed\.$")
});
static DESTROY: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^Destroy complete! Resources: ([0-9]+) destroyed\.$"));

fn infrastructure(args: &[&str], output: &str) -> Option<Outcome> {
    let action = args.iter().find(|s| !s.starts_with('-'))?;
    let (pattern, verb) = match *action {
        "plan" => (&*PLAN, "planned"),
        "apply" => (&*APPLY, "added"),
        "destroy" => (&*DESTROY, "deleted"),
        _ => return None,
    };
    let c = output
        .lines()
        .rev()
        .find_map(|line| pattern.captures(line.trim()))?;
    let resource = if &c[1] == "1" {
        " resource"
    } else {
        " resources"
    };
    let result = Outcome::new(Kind::Resource, verb).name(&c[1]);
    Some(match *action {
        "plan" => result
            .text(if &c[1] == "1" {
                " addition, "
            } else {
                " additions, "
            })
            .name(&c[2])
            .text(if &c[2] == "1" {
                " change, and "
            } else {
                " changes, and "
            })
            .name(&c[3])
            .text(if &c[3] == "1" {
                " deletion"
            } else {
                " deletions"
            }),
        "apply" => result
            .text(resource)
            .text(", changed ")
            .name(&c[2])
            .text(", and deleted ")
            .name(&c[3]),
        _ => result.text(resource),
    })
}
