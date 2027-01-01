use super::*;

pub(super) fn graphite(line: &str) -> Option<Outcome> {
    let found = GRAPHITE.captures(line)?;
    let target = github::target(Some(&found[2]), &format!("PR #{}", &found[3]))?;
    match &found[4] {
        "created" => Some(
            Outcome::new(Kind::NewReview, "created")
                .pr(target)
                .text(" from branch ")
                .name(&found[1]),
        ),
        "updated" => Some(
            Outcome::new(Kind::Review, "updated")
                .pr(target)
                .text(" from branch ")
                .name(&found[1]),
        ),
        _ => None,
    }
}
