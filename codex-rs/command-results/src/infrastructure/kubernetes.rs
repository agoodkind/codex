use super::*;

pub(super) fn kubernetes(args: &[&str], output: &str) -> Vec<Outcome> {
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
