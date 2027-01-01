use super::*;

pub(super) fn gitlab(action: &str, flags: &[&str], output: &str) -> Option<Outcome> {
    let found = output.lines().find_map(|l| MR.captures(l.trim()))?;
    let target = Part::Link(format!("{}!{}", &found[2], &found[3]), found[1].to_string());
    let (kind, verb) = match action {
        "create" if !flags.contains(&"-w") => (Kind::NewReview, "created"),
        "merge"
            if output.lines().any(|l| {
                l.contains("Merged merge request") || l.contains("Merge request merged")
            }) =>
        {
            (Kind::Review, "merged")
        }
        "update" => (
            Kind::Review,
            match (
                option(flags, &["-t", "--title"]),
                option(flags, &["-d", "--description"]),
            ) {
                (Some(_), Some(_)) => "updated the title and description of",
                (Some(_), _) => "updated the title of",
                (_, Some(_)) => "updated the description of",
                _ => return None,
            },
        ),
        "close" => (Kind::Review, "closed"),
        "reopen" => (Kind::Review, "reopened"),
        "note" => (Kind::Review, "added a comment to"),
        _ => return None,
    };
    let mut result = Outcome::new(kind, verb).text("MR ").part(target);
    if action == "create" {
        result = result
            .with(" from branch ", option(flags, &["-s", "--source-branch"]))
            .with(" into branch ", option(flags, &["-b", "--target-branch"]));
    }
    Some(result)
}
