//! [ag] Combine confirmed operations only within one disclosure group.
use super::Arc;
use super::ExecCell;
use super::HistoryCell;
use super::ToolGroup;
use super::command_results::Kind;
use super::command_results::Part;
use std::path::PathBuf;

#[derive(Clone)]
pub(super) struct Checkout {
    pub tree: usize,
    pub branch: Option<usize>,
    pub switch: usize,
    pub relation: &'static str,
    pub name: String,
}

impl ToolGroup {
    pub(super) fn reconcile(&mut self, cells: &[Arc<dyn HistoryCell>]) {
        let results = &mut self.summary.outcomes;
        if results.is_empty() || self.call_count < 2 {
            return;
        }
        let mut slots = self.slots.iter().rev().copied();
        let mut detached: Option<(usize, PathBuf)> = None;
        let mut created: Option<(usize, String)> = None;
        let mut previous = None;
        for (member, _) in self.members.iter().rev() {
            let Some(exec) = cells
                .get(*member)
                .and_then(|cell| cell.as_any().downcast_ref::<ExecCell>())
            else {
                detached = None;
                created = None;
                previous = None;
                continue;
            };
            for call in exec.iter_calls().filter(|c| !c.is_user_shell_command()) {
                let output = call.output.as_ref();
                let slot = slots.next().flatten();
                let Some(o) = output.filter(|o| o.exit_code == Some(0)) else {
                    detached = None;
                    created = None;
                    previous = None;
                    continue;
                };
                let Some(i) = slot else {
                    previous = None;
                    continue;
                };
                let [op] = results[i].as_slice() else {
                    previous = None;
                    continue;
                };
                let Some(cwd) = o.activity.cwd.as_ref() else {
                    previous = None;
                    continue;
                };
                let raw = crate::exec_command::strip_bash_lc_and_escape(&call.command);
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
                            || o.aggregated_output()
                                .contains("Preparing worktree (detached HEAD") =>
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
                    (
                        "switched to branch" | "created and switched to branch",
                        [Part::Name(branch)],
                    ) if detached.as_ref().is_some_and(|(_, dir)| dir == cwd) => {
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
                        self.worktrees.push(Checkout {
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
                    combine(
                        results,
                        j,
                        i,
                        &raw,
                        o.aggregated_output(),
                        o.git_branch.as_deref(),
                    );
                }
                previous = Some((i, cwd));
            }
        }
    }
}

fn combine(
    results: &mut [Vec<super::command_results::Outcome>],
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
fn inspection(
    op: &super::command_results::Outcome,
) -> Option<(&'static str, Vec<Part>, Option<&str>)> {
    let (verb, noun) = op.verb.split_once(' ').unwrap_or((op.verb, ""));
    // Keep concrete targets separate so a later check cannot displace the first one.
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

fn join_inspections(
    left: &super::command_results::Outcome,
    right: &super::command_results::Outcome,
) -> Option<super::command_results::Outcome> {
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
    // The width-aware grouping pass handles actions with a common scope.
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
