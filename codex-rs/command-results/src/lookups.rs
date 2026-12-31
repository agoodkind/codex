//! Match GitHub lookups in this turn to the destination of each push.
use super::Kind;
use super::Outcome;
use super::Part;
use super::github;
use super::pattern;
use regex_lite::Regex;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Default)]
pub(super) struct Heads {
    branches: HashMap<String, HashMap<String, Option<Review>>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Branch {
    pub repo: String,
    pub name: String,
    pub known: Option<Review>,
    pub ambiguous: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Review {
    pub url: String,
    pub title: String,
}

impl Review {
    pub fn valid(&self) -> bool {
        let Some(path) = self.url.strip_prefix("https://github.com/") else {
            return false;
        };
        let pieces = path.split('/').collect::<Vec<_>>();
        let [owner, repo, "pull", number] = pieces.as_slice() else {
            return false;
        };
        [owner, repo].into_iter().all(|s| {
            !matches!(*s, "" | "." | "..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }) && number.parse::<u64>().is_ok_and(|n| n > 0)
            && !self.title.trim().is_empty()
    }

    pub fn link(&self) -> Part {
        let number = self.number();
        let label = if self.title.is_empty() {
            format!("PR #{number}")
        } else {
            format!("#{number} {}", self.title)
        };
        Part::Link(label, self.url.clone())
    }

    pub fn number(&self) -> &str {
        self.url
            .rsplit_once('/')
            .map_or(&self.url, |(_, number)| number)
    }
}

impl Branch {
    pub fn link(&self) -> Option<Part> {
        if self
            .repo
            .split('/')
            .chain(self.name.split('/'))
            .any(|s| matches!(s, "" | "." | ".."))
        {
            return None;
        }
        let mut url = url::Url::parse("https://github.com").ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(self.repo.split('/'))
            .push("tree")
            .extend(self.name.split('/'));
        Some(Part::Link(self.name.clone(), url.into()))
    }
}

static DESTINATION: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^To (?:https://github\.com/|(?:git@)?github\.com:|ssh://git@github\.com/)([\w.-]+/[\w.-]+)/?$",
    )
});

impl Heads {
    fn record(&mut self, data: &Value, target: &Part) {
        let Part::Link(_, url) = target else { return };
        let Some(branch) = data.get("headRefName").and_then(Value::as_str) else {
            return;
        };
        let repo = data
            .pointer("/headRepository/nameWithOwner")
            .and_then(Value::as_str)
            .or_else(|| {
                if data.get("isCrossRepository")?.as_bool()? {
                    return None;
                }
                Some(
                    url.strip_prefix("https://github.com/")?
                        .split_once("/pull/")?
                        .0,
                )
            });
        let Some(repo) = repo else { return };
        let Some(state) = data.get("state").and_then(Value::as_str) else {
            return;
        };
        let candidate = (state == "OPEN").then(|| Review {
            url: url.clone(),
            title: data
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
        });
        self.branches
            .entry(repo.to_ascii_lowercase())
            .or_default()
            .entry(branch.to_owned())
            .and_modify(|known| match (known.as_mut(), &candidate) {
                (Some(old), Some(new)) if old.url == new.url => {
                    if old.title.is_empty() {
                        old.title.clone_from(&new.title);
                    }
                }
                _ => *known = None,
            })
            .or_insert(candidate);
    }

    pub(super) fn destination<'a>(&self, output: &'a str) -> Option<&'a str> {
        let mut remotes = output.lines().filter(|line| line.starts_with("To "));
        let remote = remotes.next()?;
        if remotes.next().is_some() {
            return None;
        }
        Some(
            DESTINATION
                .captures(remote)?
                .get(1)?
                .as_str()
                .trim_end_matches(".git"),
        )
    }

    pub(super) fn branch(&self, repo: &str, branch: &str) -> Branch {
        let repo = repo.to_ascii_lowercase();
        let entry = self
            .branches
            .get(&repo)
            .and_then(|branches| branches.get(branch));
        Branch {
            repo,
            name: branch.to_owned(),
            known: entry.cloned().flatten(),
            ambiguous: entry.is_some_and(Option::is_none),
        }
    }
}

impl github::PullRequest<'_> {
    pub(super) fn viewed(&self, output: &str, heads: &mut Heads) -> Option<Outcome> {
        let data = output
            .lines()
            .rev()
            .find(|line| line.trim_start().starts_with('{'))
            .and_then(|line| serde_json::from_str::<Value>(line).ok())
            .or_else(|| serde_json::from_str::<Value>(output).ok());
        let selected = self.selector.map(|s| s.trim_start_matches('#'));
        let number = selected.filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        let url = data
            .as_ref()
            .and_then(|row| row.get("url")?.as_str())
            .or_else(|| selected.filter(|s| s.starts_with("https://github.com/")))
            .or_else(|| {
                let line = output.trim();
                if line.starts_with("https://github.com/") && !line.contains(char::is_whitespace) {
                    Some(line)
                } else {
                    output
                        .lines()
                        .find_map(|line| line.strip_prefix("url:").map(str::trim))
                }
            });
        let target = if let Some(url) = url {
            let Part::Link(label, link) = github::target(None, url)? else {
                return None;
            };
            if link != url || number.is_some_and(|n| link.rsplit('/').next() != Some(n)) {
                return None;
            }
            Part::Link(label, link)
        } else {
            let reported = data
                .as_ref()
                .and_then(|row| row.get("number")?.as_u64())
                .map(|n| n.to_string());
            let number = number.or(reported.as_deref())?;
            github::target(self.repo, &format!("PR #{number}"))?
        };
        if let Some(row) = data {
            heads.record(&row, &target);
        }
        Some(
            Outcome::new(Kind::Lookup, "viewed")
                .pr(target.clone())
                .shortened(Outcome::short_review("viewed", target)),
        )
    }
}
