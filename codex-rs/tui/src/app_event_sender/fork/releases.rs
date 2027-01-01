pub(super) fn newest<'a, Owner: Eq>(
    owner: Owner,
    assignments: impl Iterator<Item = (Owner, &'a str)>,
    installed: impl Iterator<Item = &'a str>,
) -> Option<&'a str> {
    assignments
        .filter(|(backend, _)| *backend == owner)
        .map(|(_, version)| version)
        .chain(installed)
        .filter_map(|value| Some((codex_build_info::fork_version(value)?, value)))
        .max()
        .map(|(_, version)| version)
}

#[cfg(test)]
mod tests;
