//! [ag] Match actions by operation and scope, then list their targets in first-seen order.
use super::HyperlinkLine;
use super::layout::append;
use std::path::Path;
use std::path::PathBuf;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Family {
    Files,
    Search(String),
    Images,
    Tool,
    Program(String),
    Review,
    Combined,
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
    pub paths: Vec<Option<PathBuf>>,
    pub calls: usize,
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
            calls: 1,
        }
    }

    // Prefer the exact scope over a match that relies on the local directory.
    pub fn affinity(&self, other: &Self) -> Option<u8> {
        if self.family == Family::Combined
            || self.family != other.family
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
        self.calls += other.calls;
        if self.family == Family::Files {
            for (path, target) in other.paths.iter().zip(&other.targets) {
                if let Some(index) =
                    self.paths
                        .iter()
                        .zip(&self.targets)
                        .position(|(existing, label)| match (existing, path) {
                            (Some(a), Some(b)) => a == b,
                            _ => label == target,
                        })
                {
                    if self.paths[index].is_none() {
                        self.paths[index] = path.clone();
                    }
                } else {
                    self.paths.push(path.clone());
                    self.targets.push(target.clone());
                }
            }
            return;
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

    pub fn fit(&self, budget: usize, first: bool) -> HyperlinkLine {
        let full = self.line(false);
        if full.width() <= budget {
            return full;
        }
        let mut compact = self.clone();
        compact.suffix.clear();
        if first
            && let Some(short) = self.heading.strip_suffix(" PR")
            && compact.line(true).width() > budget
        {
            compact.heading = short.to_owned();
            if compact.line(true).width() > budget {
                compact.heading = short.replace(" and ", ", ");
            }
        }
        compact.line(true)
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
        if let Family::Search(scope) = &self.family {
            use ratatui::style::Stylize;
            line.push_span(ratatui::text::Span::raw(scope.clone()).bold(), None);
            line.push_span(" for ".into(), None);
        }
        let review = self.family == Family::Review;
        let files = self.file_labels(compact);
        let targets = files.as_deref().unwrap_or(&self.targets);
        let length = targets.len() + self.details.len();
        for (index, target) in targets.iter().enumerate() {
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
        if !self.suffix.is_empty() && !(compact && self.family == Family::Combined) {
            line.push_span(self.suffix.clone().into(), None);
        }
        if !compact
            && self.calls > 1
            && self.targets.len() == 1
            && !review
            && self.family != Family::Combined
        {
            line.push_span(format!(" ×{}", self.calls).into(), None);
        }
        line
    }

    // Only qualify colliding names. Keep aliases such as skill names intact.
    fn file_labels(&self, compact: bool) -> Option<Vec<HyperlinkLine>> {
        if self.paths.len() < 2
            || !self
                .targets
                .iter()
                .enumerate()
                .any(|(i, name)| self.targets[..i].contains(name))
        {
            return None;
        }
        let mut labels = Vec::new();
        for (i, name) in self.targets.iter().enumerate() {
            let matches: Vec<_> = self
                .paths
                .iter()
                .zip(&self.targets)
                .filter(|(_, other)| *other == name)
                .filter_map(|(path, _)| path.as_deref())
                .collect();
            if matches.len() < 2 {
                labels.push(name.clone());
                continue;
            }
            if compact {
                if self.targets[..i].contains(name) {
                    continue;
                }
                let parents = matches
                    .iter()
                    .map(|path| {
                        let suffix = distinct_suffix(path, &matches);
                        suffix
                            .parent()
                            .filter(|p| !p.as_os_str().is_empty())
                            .map_or_else(|| ".".to_owned(), |p| super::clean(&p.to_string_lossy()))
                    })
                    .collect::<Vec<_>>();
                labels.push(format!("{} ({})", name.line, parents.join(", ")).into());
            } else {
                let suffix = distinct_suffix(self.paths[i].as_deref()?, &matches);
                labels.push(super::clean(&suffix.to_string_lossy()).into());
            }
        }
        Some(labels)
    }
}

fn distinct_suffix<'a>(path: &'a Path, paths: &[&Path]) -> &'a Path {
    path.ancestors()
        .skip(1)
        .filter_map(|parent| path.strip_prefix(parent).ok())
        .find(|suffix| {
            paths
                .iter()
                .filter(|candidate| candidate.ends_with(suffix))
                .count()
                == 1
        })
        .unwrap_or(path)
}
