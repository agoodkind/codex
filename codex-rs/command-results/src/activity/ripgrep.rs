//! [ag] Build transcript labels from literal ripgrep arguments.
#[cfg(test)]
mod tests;

use super::Kind;
use super::Outcome;
use super::shell::displayable;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Mode {
    #[default]
    Search,
    Files,
    MatchingFiles,
    Count,
    Matches,
}

#[derive(Default)]
struct Search<'a> {
    mode: Mode,
    patterns: Vec<&'a str>,
    paths: Vec<&'a str>,
    include: Vec<&'a str>,
    exclude: Vec<&'a str>,
    depth: Option<&'a str>,
    before: bool,
    after: bool,
    fixed: bool,
    insensitive: bool,
    hidden: bool,
}

impl<'a> Search<'a> {
    fn parse(args: &[&'a str]) -> Option<Self> {
        let mut search = Self::default();
        let mut words = args.iter().copied();
        while let Some(word) = words.next() {
            if word == "--" {
                search.paths.extend(words);
                break;
            }
            let flags = if let Some(long) = word.strip_prefix("--") {
                let (key, value) = long
                    .split_once('=')
                    .map_or((long, None), |(k, v)| (k, Some(v)));
                let flag = match key {
                    "line-number" | "no-heading" | "heading" => "n",
                    "files" => "files",
                    "files-with-matches" => "l",
                    "count" => "c",
                    "only-matching" => "o",
                    "fixed-strings" => "F",
                    "ignore-case" => "i",
                    "hidden" => "hidden",
                    "context" => "C",
                    "before-context" => "B",
                    "after-context" => "A",
                    "glob" => "g",
                    "regexp" => "e",
                    "max-depth" => "depth",
                    _ => return None,
                };
                search.option(flag, value, &mut words)?;
                continue;
            } else if let Some(short) = word.strip_prefix('-') {
                short
            } else {
                search.paths.push(word);
                continue;
            };
            if flags.is_empty() {
                return None;
            }
            for (index, flag) in flags.char_indices() {
                if !flag.is_ascii() {
                    return None;
                }
                let rest = &flags[index + 1..];
                let takes_value = "ABCge".contains(flag);
                let value = (takes_value && !rest.is_empty()).then_some(rest);
                search.option(&flags[index..=index], value, &mut words)?;
                if takes_value {
                    break;
                }
            }
        }
        if search.mode == Mode::Files {
            if !search.patterns.is_empty() {
                return None;
            }
        } else if search.patterns.is_empty() {
            if search.paths.is_empty() {
                return None;
            }
            search.patterns.push(search.paths.remove(0));
        }
        if search.paths.contains(&"-") {
            return None;
        }
        Some(search)
    }

    fn option(
        &mut self,
        flag: &str,
        attached: Option<&'a str>,
        words: &mut impl Iterator<Item = &'a str>,
    ) -> Option<()> {
        let mut value = || attached.or_else(|| words.next());
        match flag {
            "g" => {
                let glob = value()?;
                if let Some(excluded) = glob.strip_prefix('!') {
                    if excluded.is_empty() {
                        return None;
                    }
                    self.exclude.push(excluded);
                } else {
                    self.include.push(glob);
                }
            }
            "e" => self.patterns.push(value()?),
            "depth" => {
                let depth = value()?;
                depth.parse::<usize>().ok()?;
                self.depth = Some(depth);
            }
            "A" | "B" | "C" => {
                let enabled = value()?.parse::<usize>().ok()? > 0;
                if flag != "A" {
                    self.before = enabled;
                }
                if flag != "B" {
                    self.after = enabled;
                }
            }
            _ if attached.is_some() => return None,
            "n" => {}
            "i" => self.insensitive = true,
            "F" => self.fixed = true,
            "hidden" => self.hidden = true,
            _ if self.mode != Mode::Search => return None,
            "files" => self.mode = Mode::Files,
            "l" => self.mode = Mode::MatchingFiles,
            "c" => self.mode = Mode::Count,
            "o" => self.mode = Mode::Matches,
            _ => return None,
        }
        Some(())
    }

    fn label(&self, empty: bool) -> Outcome {
        let paths = match self.paths.as_slice() {
            [] | ["."] => "the current directory".to_owned(),
            [path] => path.to_string(),
            [a, b] => format!("{a} and {b}"),
            [a, b, _] => format!("{a}, {b}, and 1 other path"),
            [a, b, rest @ ..] => format!("{a}, {b}, and {} other paths", rest.len()),
        };
        let mut terms = Vec::new();
        for pattern in &self.patterns {
            if !self.fixed
                && pattern.split('|').all(|s| {
                    !s.is_empty()
                        && s.chars()
                            .all(|c| c.is_alphanumeric() || "_ -/:".contains(c))
                })
            {
                terms.extend(pattern.split('|'));
            } else {
                terms.push(*pattern);
            }
        }
        let query = terms.join(" or ");
        let include = self.include.join(" or ");
        let scope = |op: Outcome| {
            if include.is_empty() {
                op.name(&paths)
            } else {
                op.name(&include).text(" in ").name(&paths)
            }
        };
        let read = super::read;
        let mut result = match self.mode {
            Mode::Files if include.is_empty() => read("listed files in").name(&paths),
            Mode::Files if self.paths.is_empty() => read("looked for").name(&include),
            Mode::Files => read("listed")
                .name(&include)
                .text(" files in ")
                .name(&paths),
            Mode::MatchingFiles => scope(
                read("looked for files containing")
                    .name(&format!("“{query}”"))
                    .text(" in "),
            ),
            Mode::Count => scope(read("counted lines matching").name(&query).text(" in ")),
            Mode::Matches if !empty => {
                scope(read("extracted matches for").name(&query).text(" from "))
            }
            Mode::Search if !empty && self.before && self.after => {
                scope(read("read context around").name(&query).text(" in "))
            }
            Mode::Search if !empty && self.before => {
                scope(read("read lines before").name(&query).text(" in "))
            }
            Mode::Search if !empty && self.after && self.paths.len() == 1 => {
                scope(read("read")).text(" from ").name(&query)
            }
            Mode::Search if !empty && self.after => {
                scope(read("read lines after").name(&query).text(" in "))
            }
            _ => scope(read("searched")).text(" for ").name(&query),
        };
        if self.insensitive && self.mode != Mode::Files {
            result = result.text(" ignoring case");
        }
        if !self.exclude.is_empty() {
            result = result.text(" excluding ").name(&self.exclude.join(" and "));
        }
        if let Some(depth) = self.depth {
            result = result.text(" within ").name(depth).text(if depth == "1" {
                " level"
            } else {
                " levels"
            });
        }
        if self.hidden {
            result = result.text(", including hidden files");
        }
        result
    }
}

pub(crate) fn detect(args: &[&str], exit: i32, output: &str) -> Option<Outcome> {
    if args
        .iter()
        .any(|arg| arg.is_empty() || !displayable(arg) || arg.chars().any(char::is_control))
    {
        return None;
    }
    let search = Search::parse(args)?;
    match exit {
        0 => Some(search.label(false)),
        1 if output.trim().is_empty() => {
            let message = if search.mode == Mode::Files {
                "found no files"
            } else {
                "found no matches"
            };
            Some(Outcome::new(Kind::Observation, message).shortened(search.label(true)))
        }
        _ => None,
    }
}
