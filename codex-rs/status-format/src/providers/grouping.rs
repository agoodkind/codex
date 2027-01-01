use super::ProviderSection;
use std::collections::BTreeMap;

// [ag] Sort a separate view so Overview still sees the active provider and its full name.
fn display_order(sections: &[ProviderSection]) -> Vec<&ProviderSection> {
    let mut ordered: Vec<_> = sections.iter().collect();
    if sections
        .iter()
        .all(|section| section.group_account.is_none())
    {
        return ordered;
    }
    let active_group = sections
        .iter()
        .find(|section| section.active)
        .and_then(|section| section.group_account.as_ref())
        .map(|(group, _)| group);
    ordered.sort_by_key(|&section| {
        let group_key = match &section.group_account {
            Some((group, _)) => (Some(group) != active_group, group, None),
            None => (!section.active, &section.name, Some(&section.id)),
        };
        let account = section.group_account.as_ref().map(|(_, account)| account);
        (group_key, !section.active, account, &section.id)
    });
    ordered
}

pub struct Group<'a> {
    pub section: &'a ProviderSection,
    pub start: bool,
    pub label: Option<&'a str>,
    pub title: Option<String>,
}

pub fn groups(sections: &[ProviderSection]) -> Vec<Group<'_>> {
    let mut counts = BTreeMap::new();
    for section in sections {
        if let Some(pair) = &section.group_account {
            *counts.entry(pair).or_insert(0) += 1;
        }
    }

    let mut previous_group = None;
    let mut groups = Vec::with_capacity(sections.len());
    for section in display_order(sections) {
        let group = section
            .group_account
            .as_ref()
            .map(|(group, _)| group.as_str());
        let start = group.is_none() || group != previous_group;
        previous_group = group;
        let title = section.group_account.as_ref().map(|pair @ (_, account)| {
            if counts.get(pair).is_some_and(|count| *count > 1) {
                format!("  {account} ({})", section.id)
            } else {
                format!("  {account}")
            }
        });
        groups.push(Group {
            section,
            start,
            label: group.filter(|_| start),
            title,
        });
    }
    groups
}
