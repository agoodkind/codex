use super::*;

pub(super) fn docker(args: &[&str], output: &str) -> Vec<Outcome> {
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
