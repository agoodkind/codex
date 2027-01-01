use super::*;

pub(super) fn infrastructure(args: &[&str], output: &str) -> Option<Outcome> {
    let action = args.iter().find(|s| !s.starts_with('-'))?;
    let (pattern, verb) = match *action {
        "plan" => (&*PLAN, "planned"),
        "apply" => (&*APPLY, "added"),
        "destroy" => (&*DESTROY, "deleted"),
        _ => return None,
    };
    let c = output
        .lines()
        .rev()
        .find_map(|line| pattern.captures(line.trim()))?;
    let resource = if &c[1] == "1" {
        " resource"
    } else {
        " resources"
    };
    let result = Outcome::new(Kind::Resource, verb).name(&c[1]);
    Some(match *action {
        "plan" => result
            .text(if &c[1] == "1" {
                " addition, "
            } else {
                " additions, "
            })
            .name(&c[2])
            .text(if &c[2] == "1" {
                " change, and "
            } else {
                " changes, and "
            })
            .name(&c[3])
            .text(if &c[3] == "1" {
                " deletion"
            } else {
                " deletions"
            }),
        "apply" => result
            .text(resource)
            .text(", changed ")
            .name(&c[2])
            .text(", and deleted ")
            .name(&c[3]),
        _ => result.text(resource),
    })
}
