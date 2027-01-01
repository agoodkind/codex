use super::*;

pub(super) fn git_args<'a, 'b>(mut args: &'b [&'a str]) -> Option<&'b [&'a str]> {
    while let [flag, rest @ ..] = args {
        args = match *flag {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env" => {
                rest.split_first()?.1
            }
            "--no-pager"
            | "-P"
            | "--paginate"
            | "-p"
            | "--bare"
            | "--no-optional-locks"
            | "--literal-pathspecs"
            | "--no-replace-objects" => rest,
            value
                if value.starts_with("-C")
                    || value.starts_with("-c")
                    || (value.starts_with("--") && value.contains('=')) =>
            {
                rest
            }
            _ => break,
        };
    }
    Some(args)
}

pub(super) fn git<'a>(args: &[&'a str]) -> Option<Action<'a>> {
    let (operation, args) = git_args(args)?.split_first()?;
    match *operation {
        "commit" if args.contains(&"--amend") => Some(Action::Commit("amended commit", None)),
        "commit" => Some(Action::Commit("committed", None)),
        "cherry-pick" => {
            let (_, refs) = revisions(operation, args)?;
            let source = match refs.as_slice() {
                [source] if !source.contains("..") && !source.contains('^') => Some(*source),
                _ => None,
            };
            Some(Action::Commit("cherry-picked", source))
        }
        "push" => {
            let mut words = args.iter().copied();
            let mut remote = None;
            while let Some(word) = words.next() {
                match word {
                    "-n" | "-d" | "--delete" => return None,
                    "--repo" => remote = words.next(),
                    "--receive-pack" | "--exec" | "-o" | "--push-option" => {
                        words.next()?;
                    }
                    flag if flag.starts_with("--repo=") => remote = flag.strip_prefix("--repo="),
                    flag if flag.starts_with('-') => {}
                    value if remote.is_none() => remote = Some(value),
                    _ => {}
                }
            }
            // A URL can include credentials. Show only a remote name.
            Some(Action::Push(remote.filter(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            })))
        }
        "merge" => {
            let (_, refs) = revisions(operation, args)?;
            (!refs.is_empty()).then_some(Action::Merge(refs))
        }
        "rebase" => {
            let (onto, refs) = revisions(operation, args)?;
            let upstream = refs.first().copied();
            Some(Action::Rebase(onto.or(upstream)?, onto.and(upstream)))
        }
        _ => None,
    }
}

fn revisions<'a>(operation: &str, args: &[&'a str]) -> Option<(Option<&'a str>, Vec<&'a str>)> {
    let mut words = args.iter().copied();
    let mut refs = Vec::new();
    let mut onto = None;
    while let Some(word) = words.next() {
        match word {
            "--onto" => onto = Some(words.next()?),
            "-m" if operation == "rebase" => {}
            "-x" if operation == "rebase" => {
                words.next()?;
            }
            "-m" | "--message" | "-s" | "--strategy" | "-X" | "--strategy-option" | "--exec"
            | "-F" | "--file" | "--mainline" | "--into-name" | "--cleanup" | "--author-date"
            | "--empty" | "--whitespace" => {
                words.next()?;
            }
            "--" => {
                refs.extend(words);
                break;
            }
            value if value.starts_with("--onto=") => onto = value.strip_prefix("--onto="),
            value if value.starts_with('-') => {}
            value => refs.push(value),
        }
    }
    Some((onto, refs))
}
