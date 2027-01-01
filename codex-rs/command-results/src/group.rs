//! [ag] Associate confirmed operations within a single transcript group.
use super::Kind;
use super::Outcome;
use super::Part;
use std::path::Path;
use std::path::PathBuf;

#[cfg(test)]
mod tests;

/// Keep direct messages and new review links separate from neighboring tools.
pub fn standalone(thread_message: bool, outcomes: &[Vec<Outcome>]) -> bool {
    thread_message
        || outcomes
            .iter()
            .flatten()
            .any(|op| op.kind == Kind::NewReview)
}

pub fn has_result(exit: Option<i32>, labeled: bool) -> bool {
    exit == Some(0) || labeled
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub tree: usize,
    pub branch: Option<usize>,
    pub switch: usize,
    pub relation: &'static str,
    pub name: String,
}

pub struct Call<'a> {
    pub command: &'a [String],
    pub cwd: Option<&'a Path>,
    pub slot: Option<usize>,
    pub success: bool,
    pub output: &'a str,
    pub branch: Option<&'a str>,
}

#[derive(Default, Clone)]
pub struct Associations {
    pub checkouts: Vec<Checkout>,
    // Each entry records the result slot representing one additional call.
    pub joined: Vec<usize>,
}

/// Calls arrive in execution order. A missing call breaks any pending association.
pub fn reconcile<'a>(
    results: &mut [Vec<Outcome>],
    call_count: usize,
    calls: impl Iterator<Item = Option<Call<'a>>>,
    command_text: fn(&[String]) -> String,
) -> Associations {
    let mut associations = Associations::default();
    if results.is_empty() || call_count < 2 {
        return associations;
    }
    let mut detached: Option<(usize, PathBuf)> = None;
    let mut created: Option<(usize, String)> = None;
    let mut previous = None;
    let mut reviews = Vec::new();

    for call in calls {
        let Some(call) = call.filter(|call| call.success) else {
            detached = None;
            created = None;
            previous = None;
            continue;
        };
        let Some(i) = call.slot else {
            previous = None;
            continue;
        };
        let [op] = results[i].as_slice() else {
            previous = None;
            continue;
        };
        let Some(cwd) = call.cwd else {
            previous = None;
            continue;
        };
        if matches!(
            op.kind,
            Kind::Review | Kind::Lookup | Kind::Check | Kind::Inspection
        ) && crate::local_review(call.command)
        {
            reviews.push((cwd, i));
        }
        let raw = command_text(call.command);
        if raw
            .split_whitespace()
            .any(|s| matches!(s, "-C" | "--git-dir" | "--work-tree" | "&&"))
        {
            previous = None;
            detached = None;
            created = None;
            continue;
        }
        match (op.verb, op.parts.as_slice()) {
            ("created worktree", [Part::Directory(dir, _)])
                if raw.contains("--detach")
                    || call.output.contains("Preparing worktree (detached HEAD") =>
            {
                // Resolve relative parent components without consulting the current filesystem during replay.
                let mut path = PathBuf::new();
                for component in cwd.join(dir).components() {
                    if component == std::path::Component::ParentDir {
                        path.pop();
                    } else {
                        path.push(component);
                    }
                }
                detached = Some((i, path));
                created = None;
            }
            ("created branch", [Part::Name(branch)])
                if detached.as_ref().is_some_and(|(_, dir)| dir == cwd) =>
            {
                created = Some((i, branch.clone()))
            }
            ("switched to branch" | "created and switched to branch", [Part::Name(branch)])
                if detached.as_ref().is_some_and(|(_, dir)| dir == cwd) =>
            {
                let Some((tree, _)) = detached.take() else {
                    continue;
                };
                let branch = branch.clone();
                let fresh = op.verb.starts_with("created");
                let prior = created.take().filter(|(_, b)| b == &branch);
                let relation = if fresh || prior.is_some() {
                    " for new branch "
                } else {
                    " for branch "
                };
                associations.checkouts.push(Checkout {
                    tree,
                    branch: prior.map(|(slot, _)| slot),
                    switch: i,
                    relation,
                    name: branch,
                });
            }
            ("removed worktree" | "moved worktree", _) => {
                detached = None;
                created = None
            }
            _ => {}
        }
        if let Some((j, dir)) = previous.take()
            && dir == cwd
            && !results[i].is_empty()
        {
            combine(results, j, i, &raw, call.output, call.branch);
            if results[j].is_empty() {
                associations.joined.push(i);
            } else if results[i].is_empty() {
                associations.joined.push(j);
            }
        }

        previous = Some((i, cwd));
    }
    resolve_reviews(results, &reviews);
    associations
}

// Only an unqualified lookup in this directory can identify its default repository.
fn resolve_reviews(results: &mut [Vec<Outcome>], reviews: &[(&Path, usize)]) {
    let mut repositories = std::collections::HashMap::new();
    for &(cwd, i) in reviews {
        for op in &results[i] {
            for part in &op.parts {
                if let Part::Link(_, url) = part
                    && let Some((repo, _)) = url
                        .strip_prefix("https://github.com/")
                        .and_then(|s| s.split_once("/pull/"))
                {
                    let key = repo.to_ascii_lowercase();
                    let known = repositories.entry(cwd).or_insert_with(|| Some(key.clone()));
                    if known.as_ref() != Some(&key) {
                        *known = None;
                    }
                }
            }
        }
    }
    for &(cwd, i) in reviews {
        let Some(Some(repo)) = repositories.get(cwd) else {
            continue;
        };
        for op in &mut results[i] {
            for op in
                std::iter::once(&mut op.parts).chain(op.compact.as_mut().map(|c| &mut c.parts))
            {
                for part in op {
                    if let Part::Name(number) = part
                        && number
                            .strip_prefix('#')
                            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                        && let Some(Part::Link(_, url)) =
                            crate::github::target(Some(repo), &format!("PR {number}"))
                    {
                        *part = Part::Link(number.clone(), url);
                    }
                }
            }
        }
    }
}

fn combine(
    results: &mut [Vec<Outcome>],
    j: usize,
    i: usize,
    raw: &str,
    output: &str,
    branch: Option<&str>,
) {
    let ([old], [new]) = (results[j].as_slice(), results[i].as_slice()) else {
        return;
    };
    match (old.verb, new.verb) {
        ("staged" | "staged changes", "committed")
            if matches!(
                raw.split_whitespace().collect::<Vec<_>>().as_slice(),
                ["git", "commit"] | ["git", "commit", "-m", _]
            ) =>
        {
            results[j].clear()
        }
        ("fetched", "merged") if output.lines().any(|l| l == "Fast-forward") => {
            if let ([Part::Name(source)], Some(target)) = (old.parts.as_slice(), branch)
                && source.contains('/')
                && raw == format!("git merge --ff-only {source}")
            {
                let source = source.clone();
                results[i][0].verb = "updated";
                results[i][0].parts = vec![
                    Part::Name(target.to_owned()),
                    Part::Text(" from "),
                    Part::Name(source),
                ];
                results[j].clear();
            }
        }
        ("read", "read") => {
            if let (
                [Part::Name(path), Part::Text(" at "), Part::Name(a)],
                [Part::Name(other), Part::Text(" at "), Part::Name(b)],
            ) = (old.parts.as_slice(), new.parts.as_slice())
                && path == other
                && a != b
            {
                let extra = b.clone();
                results[j][0]
                    .parts
                    .extend([Part::Text(" and "), Part::Name(extra)]);
                results[i].clear()
            }
        }
        ("viewed workflow run", "viewed workflow run")
            if old.parts == new.parts && !old.parts.is_empty() =>
        {
            results[j][0].parts.push(Part::Text(" twice"));
            results[i].clear()
        }
        _ if old.kind == Kind::Inspection && new.kind == Kind::Inspection => {
            if let Some(combined) = join_inspections(old, new) {
                results[j][0] = combined;
                results[i].clear();
            }
        }
        _ => {}
    }
}

// The API parser stores resource names as text. CLI labels include them in the verb.
fn inspection(op: &Outcome) -> Option<(&'static str, Vec<Part>, Option<&str>)> {
    let (verb, noun) = op.verb.split_once(' ').unwrap_or((op.verb, ""));
    // A concrete target needs its own entry before the terminal groups related actions.
    if noun.is_empty() && matches!(op.parts.first(), Some(Part::Name(_))) {
        return None;
    }
    if !matches!(
        verb,
        "viewed" | "listed" | "checked" | "read" | "inspected" | "searched"
    ) {
        return None;
    }
    let (tail, repo) = match op.parts.as_slice() {
        [rest @ .., Part::Text("for " | " for "), Part::Name(repo)] => (rest, Some(repo.as_str())),
        rest => (rest, None),
    };
    let mut parts = Vec::new();
    if !noun.is_empty() {
        parts.push(Part::Text(noun));
        if !tail.is_empty() {
            parts.push(Part::Text(" "))
        }
    }
    parts.extend_from_slice(tail);
    if parts.is_empty() {
        return None;
    }
    Some((verb, parts, repo))
}

fn join_inspections(left: &Outcome, right: &Outcome) -> Option<Outcome> {
    let (verb, mut parts, first) = inspection(left)?;
    let (other, second, last) = inspection(right)?;
    if left.compact.is_some()
        || right.compact.is_some()
        || matches!(
            left.verb,
            "checked working tree status" | "listed worktrees"
        )
        || matches!(
            right.verb,
            "checked working tree status" | "listed worktrees"
        )
    {
        return None;
    }
    if verb != other || (parts == second && first == last) {
        return None;
    }
    let shared = first
        .zip(last)
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    // The terminal groups actions with a common scope after measuring their labels.
    if shared || (first.is_none() && last.is_none()) {
        return None;
    }
    if let Some(repo) = first {
        parts.extend([Part::Text(" for "), Part::Name(repo.to_owned())]);
    }
    if first.is_none() && last.is_some() {
        if left.verb != "viewed latest commit" {
            return None;
        }
        parts = vec![Part::Text("latest local commit")];
    }
    parts.push(Part::Text(" and "));
    parts.extend(second);
    if let Some(repo) = last {
        parts.extend([Part::Text(" for "), Part::Name(repo.to_owned())]);
    }
    let mut result = left.clone();
    result.verb = verb;
    result.parts = parts;
    Some(result)
}
