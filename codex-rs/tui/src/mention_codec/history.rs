//! [ag] Keep selected byte ranges and command identities in selection order.

use super::*;
use std::collections::HashSet;
use std::collections::VecDeque;

// Same-label tools must also keep their spans so recall binds them in selection order.
fn plugin_tokens(mentions: &[LinkedMention]) -> HashSet<(char, &str)> {
    mentions
        .iter()
        .filter(|mention| is_cloud_plugin_mention_path(&mention.path))
        .map(|mention| (mention.sigil, mention.mention.as_str()))
        .collect()
}

pub(super) struct Bindings<'a> {
    mode: HistoryMentionMode,
    plugins: HashSet<(char, &'a str)>,
    paths: HashMap<(char, &'a str), VecDeque<&'a str>>,
}

impl<'a> Bindings<'a> {
    pub(super) fn new(mentions: &'a [LinkedMention], mode: HistoryMentionMode) -> Self {
        let plugin_tokens = plugin_tokens(mentions);
        let mut mentions_by_token: HashMap<(char, &str), VecDeque<&str>> = HashMap::new();
        for mention in mentions {
            if !matches!(
                mention.sigil,
                TOOL_MENTION_SIGIL | PLUGIN_TEXT_MENTION_SIGIL
            ) {
                continue;
            }
            mentions_by_token
                .entry((mention.sigil, mention.mention.as_str()))
                .or_default()
                .push_back(mention.path.as_str());
        }
        Self {
            mode,
            plugins: plugin_tokens,
            paths: mentions_by_token,
        }
    }

    fn uses_span(&self, path: &str) -> bool {
        is_mcp_command_path(path)
            || match self.mode {
                HistoryMentionMode::Standard => {
                    is_cloud_skill_uri(path) || is_cloud_plugin_mention_path(path)
                }
                HistoryMentionMode::Cloud => is_cloud_mention_path(path),
            }
    }

    pub(super) fn selected(&mut self, sigil: char, name: &'a str) -> Option<&'a str> {
        let key = (sigil, name);
        let path = self.paths.get(&key)?.front()?;
        if self.uses_span(path)
            || self.plugins.contains(&key)
            || (sigil == PLUGIN_TEXT_MENTION_SIGIL
                && crate::task_mentions::valid_thread_path(path).is_some())
        {
            self.paths.get_mut(&key)?.pop_front()
        } else {
            None
        }
    }

    pub(super) fn plaintext(
        &mut self,
        sigil: char,
        name: &'a str,
        has_elements: bool,
    ) -> Option<&'a str> {
        let key = (sigil, name);
        let path = self.paths.get(&key)?.front()?;
        if crate::task_mentions::valid_thread_path(path).is_none()
            && ((!self.uses_span(path) && !self.plugins.contains(&key))
                || !has_elements && !is_cloud_skill_uri(path))
        {
            self.paths.get_mut(&key)?.pop_front()
        } else {
            None
        }
    }
}

pub(super) fn selected_ranges(
    mentions: &[LinkedMention],
    ranges: Vec<Range<usize>>,
) -> Vec<Range<usize>> {
    let plugin_tokens = plugin_tokens(mentions);
    ranges
        .into_iter()
        .zip(mentions)
        .filter_map(|(range, mention)| {
            (is_cloud_mention_path(&mention.path)
                || is_mcp_command_path(&mention.path)
                || crate::task_mentions::valid_thread_path(&mention.path).is_some()
                || plugin_tokens.contains(&(mention.sigil, mention.mention.as_str())))
            .then_some(range)
        })
        .collect()
}

#[cfg(test)]
mod tests;
