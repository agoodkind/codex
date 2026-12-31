//! [ag] Match actions by operation and scope, then list their targets in first-seen order.
use super::HyperlinkLine;
use super::layout::append;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Family {
    Files,
    Images,
    Tool,
    Program(String),
    Review,
    Resource,
    Operation(&'static str),
    Clock,
}

#[derive(Clone, Default)]
pub(super) struct Scope {
    pub directory: Option<PathBuf>,
    pub repo: Option<String>,
}

impl Scope {
    fn matches(&self, other: &Self) -> bool {
        match (&self.repo, &other.repo) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (None, None) => self.directory == other.directory,
            _ => self.directory.is_some() && self.directory == other.directory,
        }
    }
}

#[derive(Clone)]
pub(super) struct Phrase {
    pub family: Family,
    pub scope: Scope,
    pub heading: String,
    pub suffix: String,
    pub targets: Vec<HyperlinkLine>,
    pub details: Vec<&'static str>,
    pub qualify: bool,
    pub paths: Vec<PathBuf>,
}

impl Phrase {
    pub fn new(family: Family, heading: &str, target: impl Into<HyperlinkLine>) -> Self {
        Self {
            family,
            scope: Scope::default(),
            heading: heading.to_owned(),
            suffix: String::new(),
            targets: vec![target.into()],
            details: Vec::new(),
            qualify: false,
            paths: Vec::new(),
        }
    }

    // Prefer the exact scope over a match that relies on the local directory.
    pub fn affinity(&self, other: &Self) -> Option<u8> {
        if self.family != other.family
            || self.heading != other.heading
            || self.suffix != other.suffix
            || !self.scope.matches(&other.scope)
        {
            return None;
        }
        Some(if self.targets.contains(&other.targets[0]) {
            3
        } else if self.scope.repo.is_some() == other.scope.repo.is_some() {
            2
        } else {
            1
        })
    }

    pub fn extend(&mut self, other: &Self) {
        if self.family == Family::Files
            && let [path] = other.paths.as_slice()
        {
            if self.paths.contains(path) {
                return;
            }
            self.paths.push(path.clone());
            if self.targets.contains(&other.targets[0]) {
                self.targets
                    .push(HyperlinkLine::from(super::clean(&path.to_string_lossy())));
                return;
            }
        }
        if self.scope.repo.is_none() {
            self.scope.repo.clone_from(&other.scope.repo);
        }
        for target in &other.targets {
            if let Some(found) = self
                .targets
                .iter_mut()
                .find(|old| self.family == Family::Review && old.line == target.line)
            {
                if found.hyperlinks.is_empty() {
                    *found = target.clone();
                }
            } else if !self.targets.contains(target) {
                self.targets.push(target.clone());
            }
        }
        for detail in &other.details {
            if !self.details.contains(detail) {
                self.details.push(detail);
            }
        }
    }

    pub fn line(&self, compact: bool) -> HyperlinkLine {
        let mut heading = self.heading.clone();
        if self.targets.len() > 1 {
            if heading.ends_with(" branch") {
                heading.push_str("es");
            } else if heading.ends_with(" worktree") {
                heading.push('s');
            }
        }
        let mut line = if self.qualify {
            HyperlinkLine::from(self.scope.repo.clone().unwrap_or_default())
        } else {
            HyperlinkLine::from(format!("{heading} "))
        };
        let review = self.family == Family::Review;
        let length = self.targets.len() + self.details.len();
        for (index, target) in self.targets.iter().enumerate() {
            if index > 0 {
                let sep = if compact || review || index + 1 < length {
                    ", "
                } else if length == 2 {
                    " and "
                } else {
                    ", and "
                };
                line.push_span(sep.into(), None);
            }
            append(&mut line, target.clone());
        }
        for (i, detail) in self.details.iter().enumerate() {
            let sep = if !compact && self.targets.len() > 1 && i + 1 == self.details.len() {
                ", and "
            } else {
                ", "
            };
            line.push_span(sep.into(), None);
            line.push_span((*detail).into(), None);
        }
        if !self.suffix.is_empty() {
            line.push_span(self.suffix.clone().into(), None);
        }
        line
    }
}
