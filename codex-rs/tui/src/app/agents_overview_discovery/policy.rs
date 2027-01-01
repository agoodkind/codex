use super::*;

pub(in crate::app) fn is_visible_in_agents_overview(thread: &Thread) -> bool {
    !thread.ephemeral && thread.attached_to_thread_id.is_none()
}

pub(in crate::app) fn is_overview_root(thread: &Thread) -> bool {
    is_visible_in_agents_overview(thread)
        && thread.parent_thread_id.is_none()
        && !matches!(
            thread.source,
            SessionSource::SubAgent(SubAgentSource::ThreadSpawn { .. })
        )
}

pub(in crate::app) fn supports_pinning(thread: &Thread, cloud: bool) -> bool {
    if !is_overview_root(thread) {
        return false;
    }
    let source = &thread.source;
    if cloud {
        return !matches!(source, SessionSource::SubAgent(_))
            && thread.originator.as_deref().is_some_and(|origin| {
                crate::app_server_session::CLOUD_ORIGINATORS.contains(&origin)
            });
    }
    matches!(
        source,
        SessionSource::Cli | SessionSource::VsCode | SessionSource::Exec | SessionSource::AppServer
    ) || matches!(source, SessionSource::Custom(source) if matches!(source.as_str(), "atlas" | "chatgpt"))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::app) enum HistorySort {
    #[default]
    Relevance,
    Created,
    Updated,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::app) enum TitleMatch {
    Exact,
    Prefix,
    Contains,
    Other,
}

impl HistorySort {
    pub(in crate::app) fn order_key(
        self,
        thread: &Thread,
        query: &str,
    ) -> (TitleMatch, std::cmp::Reverse<i64>) {
        let tier = if self == Self::Relevance {
            let title = super::super::agents_overview_view::display_title(thread).to_lowercase();
            if title == query {
                TitleMatch::Exact
            } else if title.starts_with(query) {
                TitleMatch::Prefix
            } else if title.contains(query) {
                TitleMatch::Contains
            } else {
                TitleMatch::Other
            }
        } else {
            TitleMatch::Other
        };
        (tier, std::cmp::Reverse(self.timestamp(thread)))
    }

    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::Relevance => "Relevance",
            Self::Created => "Created",
            Self::Updated => "Updated",
        }
    }

    pub(in crate::app) fn sort_key(self) -> ThreadSortKey {
        match self {
            Self::Created => ThreadSortKey::CreatedAt,
            Self::Relevance | Self::Updated => ThreadSortKey::UpdatedAt,
        }
    }

    pub(in crate::app) fn timestamp(self, thread: &Thread) -> i64 {
        match self {
            Self::Created => thread.created_at,
            Self::Relevance | Self::Updated => thread.updated_at,
        }
    }
}

pub(in crate::app) fn matches_query(thread: &Thread, query: &str) -> bool {
    let name = thread.name.as_deref().unwrap_or_default();
    let cwd = &thread.cwd;
    format!("{name} {} {cwd}", thread.preview)
        .to_lowercase()
        .contains(query)
        || thread.id.to_lowercase().contains(query)
        || thread
            .git_info
            .as_ref()
            .and_then(|git| git.branch.as_deref())
            .is_some_and(|branch| branch.to_lowercase().contains(query))
}

pub(super) fn archived_pass(
    limit: usize,
    active_has_more: bool,
    include_archived: bool,
    already_archived: bool,
) -> bool {
    limit != 0 && !active_has_more && include_archived && !already_archived
}
