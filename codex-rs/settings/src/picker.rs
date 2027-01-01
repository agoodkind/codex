//! [ag] Select provider pages, distinct account labels and supported effort defaults.

use codex_protocol::openai_models::ReasoningEffort;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerProvider {
    pub id: String,
    pub name: String,
    pub account: Option<(String, String)>,
}

#[derive(Clone, Debug)]
pub enum Destination {
    Feature(super::Page),
    Preferences,
    Delegation(Box<super::subagent::Draft>, bool),
}

#[derive(Clone, Debug)]
pub enum ProviderPage {
    Providers,
    Accounts(String),
    Models(String),
}

pub fn default_effort(
    choices: &[ReasoningEffort],
    configured: Option<&ReasoningEffort>,
    plan: Option<&ReasoningEffort>,
    default: &ReasoningEffort,
) -> Option<ReasoningEffort> {
    [configured, plan, Some(default)]
        .into_iter()
        .flatten()
        .find(|effort| choices.contains(effort))
        .cloned()
}

pub struct Providers<'a>(pub &'a [PickerProvider]);

impl ProviderPage {
    pub fn includes(&self, provider: &PickerProvider) -> bool {
        match self {
            Self::Providers => true,
            Self::Accounts(group) => provider
                .account
                .as_ref()
                .is_some_and(|(name, _)| name == group),
            Self::Models(id) => id == &provider.id,
        }
    }
}

impl Providers<'_> {
    pub fn destination(
        &self,
        page: &ProviderPage,
        provider: &PickerProvider,
        label: &str,
    ) -> (String, ProviderPage) {
        let models = ProviderPage::Models(provider.id.clone());
        let Some((group, account)) = &provider.account else {
            return (label.to_owned(), models);
        };
        if matches!(page, ProviderPage::Accounts(_)) {
            return (self.account_label(group, account, &provider.id), models);
        }
        if self.0.iter().any(|other| {
            other.id != provider.id
                && other
                    .account
                    .as_ref()
                    .is_some_and(|(other_group, _)| other_group == group)
        }) {
            return (group.clone(), ProviderPage::Accounts(group.clone()));
        }
        (group.clone(), models)
    }

    pub fn root(&self) -> ProviderPage {
        if let [provider] = self.0 {
            return ProviderPage::Models(provider.id.clone());
        }
        if let Some((group, _)) = self.0.first().and_then(|p| p.account.as_ref())
            && self
                .0
                .iter()
                .all(|p| p.account.as_ref().is_some_and(|(g, _)| g == group))
        {
            return ProviderPage::Accounts(group.clone());
        }
        ProviderPage::Providers
    }

    fn account_label(&self, group: &str, account: &str, id: &str) -> String {
        if self.0.iter().any(|p| {
            p.id != id
                && p.account
                    .as_ref()
                    .is_some_and(|(g, a)| g == group && a == account)
        }) {
            format!("{account} ({id})")
        } else {
            account.to_string()
        }
    }

    pub fn display_name(&self, provider: &PickerProvider) -> String {
        let id = &provider.id;
        if let Some((group, account)) = &provider.account {
            return format!("{group} › {}", self.account_label(group, account, id));
        }
        if self.0.iter().any(|p| {
            &p.id != id
                && (p.name == provider.name
                    || p.account.as_ref().is_some_and(|(g, _)| g == &provider.name))
        }) {
            format!("{} ({id})", provider.name)
        } else {
            provider.name.clone()
        }
    }
}

pub fn selectable_providers(
    mut providers: Vec<PickerProvider>,
    active: &str,
    replace_missing: bool,
) -> Vec<PickerProvider> {
    if replace_missing {
        providers.retain(|entry| entry.id != active);
    } else if !providers.iter().any(|entry| entry.id == active) || providers.len() < 2 {
        providers.clear();
    }
    providers
}

pub enum Discovery {
    Models,
    Empty,
    Failed,
}

impl Discovery {
    pub fn from_result<Model>(
        result: &Result<Vec<Model>, String>,
        visible: impl Fn(&Model) -> bool,
    ) -> Self {
        match result {
            Ok(models) if models.iter().any(visible) => Self::Models,
            Ok(_) => Self::Empty,
            Err(_) => Self::Failed,
        }
    }

    pub fn wait_for_providers(self, loading: bool, providers_pending: bool) -> bool {
        loading && providers_pending && !matches!(self, Self::Models)
    }
}
