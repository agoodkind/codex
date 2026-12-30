//! [ag] Interpret GitHub CLI results without copying title or body text into headings.
use super::Kind;
use super::Outcome;
use super::Part;
use super::Turn;
use regex_lite::Regex;
use std::sync::LazyLock;

#[derive(Default)]
pub(super) struct PullRequest<'a> {
    action: &'a str,
    pub(super) repo: Option<&'a str>,
    pub(super) selector: Option<&'a str>,
    head: Option<&'a str>,
    base: Option<&'a str>,
    title: bool,
    body: bool,
    edits: Vec<Edit>,
}

struct Edit {
    verb: &'static str,
    value: String,
    relation: &'static str,
    after: bool,
}

pub(super) fn parse<'a>(args: &[&'a str]) -> Option<PullRequest<'a>> {
    let mut pr = PullRequest::default();
    let mut words = args.iter().copied();
    let mut command = false;
    while let Some(word) = words.next() {
        let (flag, attached) = if word.starts_with("--") {
            word.split_once('=')
                .map_or((word, None), |(key, value)| (key, Some(value)))
        } else if word.starts_with('-') && word.len() > 2 && word.is_char_boundary(2) {
            (
                &word[..2],
                Some(word[2..].strip_prefix('=').unwrap_or(&word[2..])),
            )
        } else {
            (word, None)
        };
        let mut value = || attached.or_else(|| words.next());
        match flag {
            "-R" | "--repo" => pr.repo = Some(value()?),
            "--hostname" => {
                value()?;
            }
            "pr" if !command => command = true,
            _ if !command => return None,
            _ if pr.action.is_empty() => {
                if !matches!(
                    word,
                    "create" | "edit" | "merge" | "comment" | "close" | "ready" | "view"
                ) {
                    return None;
                }
                pr.action = word;
            }
            "--dry-run" | "--help" | "-h" | "--web" | "-w" | "--auto" | "--disable-auto"
            | "--delete-last" | "--undo" => return None,
            "--json" | "--jq" | "-q" | "--template" | "-t" if pr.action == "view" => {
                value()?;
            }
            "-H" | "--head" => pr.head = Some(value()?),
            "-B" | "--base" => pr.base = Some(value()?),
            "-t" | "--title" => {
                value()?;
                pr.title = true;
            }
            "-b" | "--body" | "-F" | "--body-file" => {
                value()?;
                pr.body = true;
            }
            "--remove-milestone" if attached != Some("false") => pr.edits.push(Edit {
                verb: "removed the milestone from",
                value: String::new(),
                relation: "",
                after: false,
            }),
            "--attach" => {
                let path = value()?.split('#').next()?;
                let name = path.rsplit(['/', '\\']).next()?;
                pr.edits.push(Edit {
                    verb: "attached",
                    value: name.into(),
                    relation: " to ",
                    after: false,
                });
            }
            "-m" | "--milestone" if pr.action == "edit" => pr.edits.push(Edit {
                verb: "set the milestone of",
                value: value()?.into(),
                relation: " to ",
                after: true,
            }),
            "--add-label" | "--remove-label" | "--add-reviewer" | "--remove-reviewer"
            | "--add-assignee" | "--remove-assignee" | "--add-project" | "--remove-project" => {
                let (verb, relation, after) = match flag {
                    "--add-label" => ("added label", " to ", false),
                    "--remove-label" => ("removed label", " from ", false),
                    "--add-reviewer" => ("requested a review from", " on ", false),
                    "--remove-reviewer" => ("removed", " as a reviewer from ", false),
                    "--add-assignee" => ("assigned", " to ", true),
                    "--remove-assignee" => ("unassigned", " from ", false),
                    "--add-project" => ("added", " to project ", true),
                    _ => ("removed", " from project ", true),
                };
                for item in value()?.split(',').filter(|s| !s.is_empty()) {
                    let value = if flag.ends_with("reviewer") || flag.ends_with("assignee") {
                        format!("@{}", item.trim_start_matches('@'))
                    } else {
                        item.to_owned()
                    };
                    pr.edits.push(Edit {
                        verb,
                        relation,
                        after,
                        value,
                    });
                }
            }
            _ if !word.starts_with('-') && pr.selector.is_none() => pr.selector = Some(word),
            _ => {}
        }
    }
    (!pr.action.is_empty()).then_some(pr)
}

impl PullRequest<'_> {
    pub(super) fn record_view(&self, output: &str, turn: &mut Turn) -> bool {
        if self.action != "view" {
            return false;
        }
        if let Some((url, head, base)) = merged_branches(output) {
            turn.merged.insert(url, (head, base));
        }
        true
    }

    // A successful non-interactive merge can print nothing. Require an exact
    // match with a later GitHub result, including the owner and repository.
    pub(super) fn confirmed_merge(&self, turn: &Turn) -> Option<Outcome> {
        if self.action != "merge" || turn.merged.is_empty() {
            return None;
        }
        let selector = self.selector?;
        let url = if selector.bytes().all(|b| b.is_ascii_digit()) {
            format!("https://github.com/{}/pull/{selector}", self.repo?)
        } else {
            selector.to_owned()
        };
        turn.merged.get(&url)?;
        self.outcome(&url, None, turn)
    }

    pub(super) fn outcome(&self, line: &str, branch: Option<&str>, turn: &Turn) -> Option<Outcome> {
        let target = target(self.repo, line)?;
        let verb = match self.action {
            "create" => "created",
            "comment" => "added a comment to",
            "close" => "closed",
            "ready" => "marked",
            "merge" => "merged",
            "edit" => return self.edited(target),
            _ => return None,
        };
        let kind = if self.action == "create" {
            Kind::NewReview
        } else {
            Kind::Review
        };
        let result = Outcome::new(kind, verb);
        let result = match self.action {
            "create" => result
                .pr(target)
                .with(" from branch ", self.head.or(branch))
                .with(" into branch ", self.base),
            "ready" => result.pr(target).text(" ready for review"),
            "merge" => {
                let branches = match &target {
                    Part::Link(_, url) => turn.merged.get(url).cloned().or_else(|| {
                        merged_branches(line)
                            .filter(|(found, _, _)| found == url)
                            .map(|(_, head, base)| (head, base))
                    }),
                    _ => None,
                };
                if let Some((head, base)) = branches {
                    result
                        .name(&head)
                        .text(" into ")
                        .name(&base)
                        .text(" (")
                        .pr(target)
                        .text(")")
                } else {
                    result.pr(target)
                }
            }
            _ => result.pr(target),
        };
        Some(result)
    }

    fn edited(&self, target: Part) -> Option<Outcome> {
        let mut result = match (self.title, self.body) {
            (true, true) => Some(
                Outcome::new(Kind::Review, "updated the title and description of")
                    .pr(target.clone()),
            ),
            (true, false) => {
                Some(Outcome::new(Kind::Review, "updated the title of").pr(target.clone()))
            }
            (false, true) => {
                Some(Outcome::new(Kind::Review, "updated the description of").pr(target.clone()))
            }
            _ => None,
        };
        if let Some(base) = self.base {
            let change = Outcome::new(Kind::Review, "changed the base branch of")
                .pr(target.clone())
                .text(" to ")
                .name(base);
            result = Some(combine(result, change));
        }
        let label = match self.edits.as_slice() {
            [edit] if result.is_none() => match edit.verb {
                "added label" => Some("added label to"),
                "removed label" => Some("removed label from"),
                _ => None,
            },
            _ => None,
        };
        for edit in &self.edits {
            let mut change = Outcome::new(Kind::Review, edit.verb);
            if edit.after {
                change = change
                    .pr(target.clone())
                    .text(edit.relation)
                    .name(&edit.value);
            } else if result.is_some() && edit.relation == " to " {
                change = change.name(&edit.value);
            } else {
                if !edit.value.is_empty() {
                    change = change.name(&edit.value).text(edit.relation);
                }
                change = change.pr(target.clone());
            }
            result = Some(combine(result, change));
        }
        if let Some(verb) = label {
            return Some(result?.shortened(Outcome::short_review(verb, target)));
        }
        result
    }
}

fn combine(previous: Option<Outcome>, next: Outcome) -> Outcome {
    let Some(mut result) = previous else {
        return next;
    };
    result = result.text(" and ").text(next.verb).text(" ");
    result.parts.extend(next.parts);
    result
}

impl Outcome {
    pub(super) fn pr(mut self, target: Part) -> Self {
        self.parts.push(Part::Text("PR "));
        if matches!(self.kind, Kind::NewReview | Kind::Lookup)
            && let Part::Link(label, url) = &target
            && let Some((repo, number)) = label.rsplit_once('#')
        {
            return self
                .part(Part::Link(format!("#{number}"), url.clone()))
                .text(" in ")
                .part(Part::Link(repo.to_owned(), url.clone()));
        }
        self.part(target)
    }
}

static PR_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:^|[\s(<"])(?P<url>https://github\.com/(?P<repo>[\w.-]+/[\w.-]+)/pull/(?P<number>[0-9]+))(?:$|[\s/?#)>.,"])"#)
        .unwrap_or_else(|err| panic!("invalid pull request URL regex: {err}"))
});

static PR_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|\s)(?:(?P<repo>[\w.-]+/[\w.-]+)#|(?:pull request|PR)\s+#?)(?P<number>[0-9]+)\b",
    )
    .unwrap_or_else(|err| panic!("invalid pull request number regex: {err}"))
});

pub(super) fn target(repo: Option<&str>, line: &str) -> Option<Part> {
    let (repo, number) = if let Some(found) = PR_URL.captures(line) {
        (
            Some(found.name("repo")?.as_str()),
            found.name("number")?.as_str(),
        )
    } else {
        let found = PR_NUMBER.captures(line)?;
        (
            found.name("repo").map(|m| m.as_str()).or(repo),
            found.name("number")?.as_str(),
        )
    };
    let Some((owner, name)) =
        repo.and_then(|r| r.strip_prefix("github.com/").unwrap_or(r).split_once('/'))
    else {
        return Some(Part::Name(format!("#{number}")));
    };
    if [owner, name].iter().all(|s| {
        !s.is_empty()
            && !matches!(*s, "." | "..")
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    }) {
        Some(Part::Link(
            format!("{owner}/{name}#{number}"),
            format!("https://github.com/{owner}/{name}/pull/{number}"),
        ))
    } else {
        Some(Part::Name(format!("#{number}")))
    }
}

fn merged_branches(line: &str) -> Option<(String, String, String)> {
    let data: serde_json::Value = serde_json::from_str(line).ok()?;
    if data.get("state")? != "MERGED" {
        return None;
    }
    Some((
        data.get("url")?.as_str()?.to_owned(),
        data.get("headRefName")?.as_str()?.to_owned(),
        data.get("baseRefName")?.as_str()?.to_owned(),
    ))
}
