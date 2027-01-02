//! [ag] Derive grouping keys from typed results before formatting the heading.
use super::Action;
use super::ExecCall;
use super::HyperlinkLine;
use super::Kind;
use super::Outcome;
use super::Part;
use super::group::Family;
use super::group::Phrase;
use ratatui::style::Stylize;
use ratatui::text::Span;

pub(super) fn describe(action: &Action, call: Option<&ExecCall>) -> Option<Phrase> {
    let mut phrase = match action {
        Action::Read(name) => {
            let mut phrase = Phrase::new(Family::Files, "Read", name.clone());
            let path = match call?.parsed.as_slice() {
                [codex_protocol::parse_command::ParsedCommand::Read { path, .. }] => {
                    Some(path.clone())
                }
                _ => None,
            };
            phrase.paths.push(path);
            phrase
        }
        Action::Program(tool, task) => Phrase::new(
            Family::Program(tool.clone()),
            &format!("Ran {tool}"),
            task.clone(),
        ),
        Action::Call(tool) => Phrase::new(Family::Tool, "Called", tool.clone()),
        Action::Rich(image) => Phrase::new(Family::Images, "Viewed", image.clone()),
        Action::Target(verb, target, suffix) => {
            let mut phrase = Phrase::new(Family::Operation(verb), verb, target.clone());
            phrase.suffix = suffix.clone();
            phrase
        }
        Action::Result(ops) => {
            let [op] = ops.as_slice() else {
                return None;
            };
            result(op)?
        }
        _ => return None,
    };
    if let Some(call) = call {
        if phrase.family == Family::Review && !codex_command_results::local_review(&call.command) {
            return phrase.scope.repo.is_some().then_some(phrase);
        }
        if call.command.iter().any(|arg| {
            arg.split_whitespace()
                .any(|s| matches!(s, "-C" | "--git-dir" | "--work-tree" | "&&" | "||" | ";"))
        }) {
            return None;
        }
        phrase.scope.directory = call.output.as_ref()?.activity.cwd.clone();
    }
    Some(phrase)
}

fn result(result: &Outcome) -> Option<Phrase> {
    let short = result.compact.as_deref().unwrap_or(result);
    let parts = short.parts.as_slice();
    if let ("searched", [Part::Name(scope), Part::Text(" for "), Part::Name(query)]) =
        (short.verb, parts)
    {
        let mut target = HyperlinkLine::default();
        target.push_span(Span::raw(query.clone()).bold(), None);
        return Some(Phrase::new(
            Family::Search(scope.clone()),
            "Searched",
            target,
        ));
    }
    if let Some(detail) = review_detail(result, short) {
        let (label, link) = match parts {
            [Part::Link(label, url)] | [Part::Text("PR "), Part::Link(label, url)] => {
                (label, Some(url.as_str()))
            }
            [Part::Text("PR "), Part::Name(label)] => (label, None),
            _ => return None,
        };
        let (repo, id) = label.rsplit_once('#')?;
        let mut number = HyperlinkLine::default();
        number.push_span(Span::raw(format!("#{id}")).bold().underlined(), link);
        let mut phrase = Phrase::new(Family::Review, "Viewed PR", number);
        phrase.scope.repo = (!repo.is_empty()).then(|| repo.to_owned()).or_else(|| {
            link?
                .strip_prefix("https://github.com/")?
                .split_once("/pull/")
                .map(|(repo, _)| repo.to_owned())
        });
        if detail != "details" {
            phrase.details.push(detail);
        }
        return Some(phrase);
    }
    if result.kind == Kind::Inspection
        && short.verb == "checked"
        && let [Part::Name(clock)] = parts
    {
        return Some(Phrase::new(Family::Clock, "Checked", clock.clone()));
    }
    if result.kind == Kind::Inspection {
        let (verb, object) = short.verb.split_once(' ').unwrap_or((short.verb, ""));
        let (rest, repo) = match parts {
            [rest @ .., Part::Text("for " | " for "), Part::Name(repo)] => (rest, Some(repo)),
            _ => (parts, None),
        };
        if matches!(verb, "viewed" | "listed") {
            let resource = match rest {
                [Part::Text(noun)] => Some(*noun),
                [] if !object.is_empty() => Some(object),
                _ => None,
            };
            if let Some(noun) = resource {
                let mut phrase = Phrase::new(Family::Resource, &title(verb), noun);
                if let Some(repo) = repo {
                    phrase.scope.repo = Some(repo.clone());
                    phrase.suffix = format!(" for {repo}");
                }
                return Some(phrase);
            }
        }
    }
    // A command with several operands keeps their relationships within one item.
    let mut item = HyperlinkLine::default();
    for part in parts {
        match part {
            Part::Name(name) => item.push_span(Span::raw(name.clone()).bold(), None),
            Part::Text(text) => item.push_span((*text).into(), None),
            Part::Directory(path, label) => {
                super::super::directories::append(&mut item, path, label.clone())
            }
            Part::Link(label, url) => {
                item.push_span(Span::raw(label.clone()).bold().underlined(), Some(url))
            }
        }
    }
    if item.width() == 0
        || matches!(
            result.kind,
            Kind::Failure | Kind::Attempt | Kind::Observation | Kind::NewReview | Kind::Review
        )
    {
        return None;
    }
    Some(Phrase::new(
        Family::Operation(short.verb),
        &title(short.verb),
        item,
    ))
}

fn title(verb: &str) -> String {
    let mut title = verb.to_owned();
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    title
}

fn review_detail(result: &Outcome, short: &Outcome) -> Option<&'static str> {
    Some(match (result.kind, short.verb) {
        (Kind::Lookup, "viewed") => "details",
        (Kind::Lookup, "viewed description of") => "description",
        (Kind::Lookup, "viewed files for") => "files",
        (Kind::Lookup, "viewed reviews for") => "reviews",
        (Kind::Lookup, "viewed comments for") => "comments",
        (Kind::Lookup, "viewed commits for") => "commits",
        (Kind::Inspection, "diffed") if short.kind == Kind::Review => "diff",
        (Kind::Check, "checked") => "checks",
        _ => return None,
    })
}
