//! [ag] Order finished headings without moving the calls in the transcript.
use super::*;
use group::Family;
use group::Phrase;
use ratatui::style::Stylize;
use ratatui::text::Span;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Priority {
    Published,
    Change,
    Check,
    Read,
    Other,
}

fn outcome(op: &Outcome) -> Priority {
    let verb = op.verb.split_whitespace().next().unwrap_or_default();
    match op.kind {
        Kind::Failure | Kind::Attempt => Priority::Other,
        Kind::Check | Kind::Build => Priority::Check,
        Kind::Lookup | Kind::Observation => Priority::Read,
        Kind::Inspection => match verb {
            "checked" | "verified" => Priority::Check,
            "ran" => Priority::Other,
            _ => Priority::Read,
        },
        _ => match verb {
            "merged" | "deployed" | "published" | "released" => Priority::Published,
            "built" | "tested" | "checked" | "verified" => Priority::Check,
            "viewed" | "listed" | "read" | "searched" => Priority::Read,
            _ => Priority::Change,
        },
    }
}

pub(super) fn rank(action: &Action) -> Priority {
    match action {
        Action::Result(ops) => ops.iter().map(outcome).min().unwrap_or(Priority::Other),
        Action::Read(_) | Action::Rich(_) => Priority::Read,
        Action::Target("Checked", ..) => Priority::Check,
        Action::Target("Fetched", ..) => Priority::Change,
        Action::Target(..) => Priority::Read,
        _ => Priority::Other,
    }
}

pub(super) fn review_link(part: &Part) -> Option<(String, String)> {
    let Part::Link(label, url) = part else {
        return None;
    };
    let (_, number) = label.rsplit_once('#')?;
    if number.is_empty()
        || !number.bytes().all(|b| b.is_ascii_digit())
        || !url.starts_with("https://github.com/")
        || !url.ends_with(&format!("/pull/{number}"))
    {
        return None;
    }
    Some((format!("#{number}"), url.clone()))
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Review(String),
    Branch(PathBuf, String),
    Worktree(PathBuf),
    Package(PathBuf, String),
}

pub(super) struct Target {
    key: Key,
    verb: &'static str,
    noun: &'static str,
    label: HyperlinkLine,
    suffix: String,
}

pub(super) fn target(call: &ExecCall, ops: &[Outcome], state: State) -> Option<Target> {
    let [op] = ops else { return None };
    if state != State::Done {
        return None;
    }
    let parts = op.parts.as_slice();
    if matches!(op.kind, Kind::Lookup | Kind::Review)
        || (op.kind == Kind::Check && op.verb == "checked")
    {
        let verb = match (op.kind, op.verb) {
            (Kind::Lookup, "viewed") => "viewed",
            (Kind::Check, "checked") => "checked",
            (Kind::Review, "merged" | "closed") => op.verb,
            (
                Kind::Review,
                "updated the title of"
                | "updated the description of"
                | "updated the title and description of",
            ) => "edited",
            _ => return None,
        };
        let mut links = parts.iter().filter_map(review_link);
        let (number, url) = links.next()?;
        if links.next().is_some() {
            return None;
        }
        let mut label = HyperlinkLine::default();
        label.push_span(Span::raw(number).bold().underlined(), Some(&url));
        let suffix = parts
            .windows(2)
            .find_map(|pair| match pair {
                [Part::Text(" into "), Part::Name(base)] => Some(format!(" into {base}")),
                _ => None,
            })
            .unwrap_or_default();
        return Some(Target {
            key: Key::Review(url.to_ascii_lowercase()),
            verb,
            noun: " PR",
            label,
            suffix,
        });
    }
    let cwd = call.output.as_ref()?.activity.cwd.as_ref()?;
    if call.command.iter().any(|arg| {
        arg.split_whitespace().any(|s| {
            matches!(
                s,
                "-C" | "--git-dir" | "--work-tree" | "--manifest-path" | "&&" | "||" | ";"
            ) || s.starts_with("--manifest-path=")
        })
    }) {
        return None;
    }
    let mut suffix = String::new();
    let (key, verb, noun, label) = match (op.kind, op.verb, parts) {
        (
            Kind::Branch,
            "created branch" | "switched to branch" | "deleted branch",
            [Part::Name(name)],
        ) => (
            Key::Branch(cwd.to_owned(), name.clone()),
            op.verb.strip_suffix(" branch")?,
            " branch",
            name.clone().into(),
        ),
        (
            Kind::Branch,
            "created worktree" | "removed worktree",
            [Part::Directory(path, label), rest @ ..],
        ) => {
            let mut target = HyperlinkLine::default();
            super::super::directories::append(&mut target, path, label.clone());
            if let [Part::Text(relation), Part::Name(branch)] = rest {
                suffix = format!("{relation}{branch}");
            }
            (
                Key::Worktree(cwd.join(path)),
                op.verb.strip_suffix(" worktree")?,
                " worktree",
                target,
            )
        }
        (
            Kind::Build,
            "built" | "checked",
            [
                Part::Text("Cargo project"),
                Part::Text(" "),
                Part::Name(name),
            ],
        ) => (
            Key::Package(cwd.to_owned(), name.clone()),
            op.verb,
            "",
            name.clone().into(),
        ),
        (
            Kind::Check,
            "ran",
            [
                _,
                Part::Text(" tests" | " test"),
                Part::Text(" in "),
                Part::Name(name),
                ..,
            ],
        ) => (
            Key::Package(cwd.to_owned(), name.clone()),
            "tested",
            "",
            name.clone().into(),
        ),
        _ => return None,
    };
    Some(Target {
        key,
        verb,
        noun,
        label,
        suffix,
    })
}

impl Brief {
    pub(super) fn finish(&mut self, mut targets: Vec<Option<Target>>) {
        self.finished = true;
        for checkout in std::mem::take(&mut self.checkouts) {
            let Some(entry) = self.actions.get_mut(checkout.tree) else {
                continue;
            };
            let Action::Result(ops) = &mut entry.action else {
                continue;
            };
            let Some(tree) = ops.first_mut() else {
                continue;
            };
            tree.parts
                .extend([Part::Text(checkout.relation), Part::Name(checkout.name)]);
            entry.phrase = None;
            entry.calls += 1 + usize::from(checkout.branch.is_some());
            targets[checkout.tree] = None;
            for i in checkout.branch.into_iter().chain([checkout.switch]) {
                targets[i] = None;
                self.actions[i].action = Action::Joined;
            }
        }
        let mut groups = HashMap::<Key, Vec<(usize, Target)>>::new();
        for (i, target) in targets.into_iter().enumerate() {
            if let Some(target) = target {
                groups
                    .entry(target.key.clone())
                    .or_default()
                    .push((i, target));
            }
        }
        for members in groups.into_values() {
            let mut verbs = Vec::new();
            let mut suffix = String::new();
            let mut conflict = false;
            for (_, target) in &members {
                if !verbs.contains(&target.verb) {
                    verbs.push(target.verb);
                }
                if !target.suffix.is_empty() {
                    if !suffix.is_empty() && suffix != target.suffix {
                        conflict = true;
                    }
                    suffix.clone_from(&target.suffix);
                }
            }
            if verbs.len() < 2 || conflict {
                continue;
            }
            let (first, target) = &members[0];
            let last = verbs.pop().unwrap();
            let mut heading = format!("{} and {last}{}", verbs.join(", "), target.noun);
            heading[..1].make_ascii_uppercase();
            let mut phrase = Phrase::new(Family::Combined, &heading, target.label.clone());
            phrase.suffix = suffix;
            phrase.calls = members.len();
            let mut rank = self.actions[*first].priority;
            for (index, _) in members.iter().skip(1) {
                rank = rank.min(self.actions[*index].priority);
                self.actions[*index].action = Action::Joined;
            }
            let entry = &mut self.actions[*first];
            entry.priority = rank;
            entry.calls = members.len();
            entry.phrase = Some(phrase);
        }
        self.actions
            .retain(|entry| entry.calls > 0 && !matches!(&entry.action, Action::Joined));
        self.actions.sort_by_key(|entry| entry.priority);
    }
}
