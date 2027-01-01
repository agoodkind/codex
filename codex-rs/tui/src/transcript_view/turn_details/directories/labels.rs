pub(super) fn distinct_suffix<'a>(
    path: &'a str,
    branch: Option<&str>,
    paths: &[(&str, Option<String>)],
) -> Option<&'a str> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed
        .rmatch_indices(['/', '\\'])
        .map(|(offset, _)| &trimmed[offset + 1..])
        .find(|suffix| {
            !paths.iter().any(|(other, other_branch)| {
                *other != path
                    && (branch.is_none()
                        || other_branch.is_none()
                        || branch == other_branch.as_deref())
                    && other
                        .trim_end_matches(['/', '\\'])
                        .strip_suffix(*suffix)
                        .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['/', '\\']))
            })
        })
}

#[cfg(test)]
mod tests;
