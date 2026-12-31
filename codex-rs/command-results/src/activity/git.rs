use super::*;
pub(super) fn label(args: &[&str]) -> Option<Outcome> {
    let (op, args) = args.split_first()?;
    Some(match *op {
        "status" => read("checked working tree status"),
        "diff" => read(if args.contains(&"--check") {
            "checked for whitespace errors"
        } else if args.contains(&"--stat") {
            "viewed change statistics"
        } else if args.contains(&"--name-only") {
            "listed changed files"
        } else if args.contains(&"--staged") || args.contains(&"--cached") {
            "viewed staged changes"
        } else {
            "viewed changes"
        }),
        "show" => {
            if let [spec] = args
                && !spec.starts_with('-')
                && let Some((rev, path)) = spec.split_once(':')
                && identifier(rev)
                && !path.contains("://")
            {
                read("read").name(path).text(" at ").name(rev)
            } else {
                read("viewed Git object")
            }
        }
        "log" => read(if args.contains(&"-1") {
            "viewed latest commit"
        } else {
            "viewed commit history"
        }),
        "add" if !args.is_empty() && !args.contains(&"-n") => {
            let paths = operands(args, &[]);
            if paths.len() > 1 && paths.iter().all(|p| !p.contains(['*', '?']) && *p != ".") {
                change("staged").name(&format!("{} paths", paths.len()))
            } else {
                change("staged changes")
            }
        }
        "restore" => change("restored files"),
        "fetch" if matches!(args,[remote,branch] if !remote.starts_with('-') && !branch.starts_with('-') && identifier(remote) && identifier(branch)) => {
            change("fetched").name(&args.join("/"))
        }
        "fetch" => change("fetched").name(
            args.first()
                .copied()
                .filter(|r| identifier(r) && !r.starts_with('-'))
                .unwrap_or("remote references"),
        ),
        "branch"
            if args.is_empty()
                || matches!(
                    args.first(),
                    Some(&("--list" | "-a" | "-r" | "-vv" | "--all" | "--merged" | "--contains"))
                ) =>
        {
            read("listed branches")
        }
        "branch" if args == ["--show-current"] => read("checked current branch"),
        "worktree" if args.first() == Some(&"list") => read("listed worktrees"),
        "worktree" if args.first() == Some(&"prune") && !args.contains(&"-n") => {
            change("pruned worktree records")
        }
        "rev-parse" => read("resolved").name(
            args.first()
                .copied()
                .filter(|r| identifier(r) && !r.starts_with('-'))
                .unwrap_or("Git metadata"),
        ),
        "rev-list" => read("listed revisions"),
        "ls-files" => read("listed repository files"),
        "ls-remote" => read("viewed remote references"),
        "cherry" => read("compared commits with upstream"),
        "remote" if args.is_empty() || args == ["-v"] => read("viewed remotes"),
        "merge-base" => read("checked common ancestry"),
        _ => return None,
    })
}
