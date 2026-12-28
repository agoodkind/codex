//! Provider editor drafts retain only changed fields, keeping server-only settings out of writes.

use super::super::Field;
use super::super::provider_fields;
use codex_app_server_protocol::BedrockProviderId;
use codex_app_server_protocol::BedrockSettingsParams;
use codex_app_server_protocol::CustomGatewaySettingsParams;
use codex_app_server_protocol::GcpProviderId;
use codex_app_server_protocol::GcpSettingsParams;
use codex_app_server_protocol::ModelProviderConfigWriteParams;
use codex_app_server_protocol::ModelProviderSummary;
use codex_app_server_protocol::ProviderSettings;
use codex_app_server_protocol::ProviderSettingsPatch;
use codex_model_provider_info::AMAZON_BEDROCK_PROVIDER_ID;
use codex_model_provider_info::AMAZON_BEDROCK_RUNTIME_PROVIDER_ID;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[derive(Clone, Default)]
pub(crate) struct Draft {
    pub(in crate::app::provider) provider: Option<ModelProviderSummary>,
    model_list: Option<String>,
    pub(super) changes: BTreeMap<Field, String>,
    pub(super) variables: BTreeSet<String>,
    pub(super) selected: usize,
}

impl Draft {
    pub(crate) fn new(
        provider: Option<ModelProviderSummary>,
        catalog: &[ModelProviderSummary],
    ) -> Self {
        let variables = catalog
            .iter()
            .flat_map(provider_fields)
            .filter(|(field, _)| matches!(field, Field::Variable | Field::ExternalAuth))
            .filter_map(|(_, name)| name.map(str::to_owned))
            .collect();
        Self {
            model_list: provider
                .as_ref()
                .and_then(|p| p.models.as_ref())
                .map(|ids| ids.join(", ")),
            provider,
            variables,
            ..Self::default()
        }
    }

    pub(super) fn fields(&self) -> Vec<(Field, Option<&str>)> {
        let Some(p) = &self.provider else {
            return vec![
                (Field::Id, None),
                (Field::Name, None),
                (Field::Url, None),
                (Field::Variable, None),
                (Field::Models, None),
                (Field::Discover, Some("On")),
                (Field::Group, None),
                (Field::Account, None),
            ];
        };
        let mut fields = provider_fields(p);
        if matches!(p.settings, ProviderSettings::CustomGateway { .. }) {
            fields.push((Field::Models, self.model_list.as_deref()));
            fields.push((
                Field::Discover,
                Some(if p.discover_models { "On" } else { "Off" }),
            ));
            fields.push((Field::Group, p.group.as_deref()));
            fields.push((Field::Account, p.account.as_deref()));
        }
        fields
            .into_iter()
            .filter(|(field, value)| match field {
                // With no reported profile, preserve possible credential-export authentication.
                Field::Profile => value.is_some(),
                Field::ManagedUrl | Field::ExternalAuth => false,
                _ => true,
            })
            .collect()
    }

    pub(super) fn value<'a>(&'a self, field: Field, original: Option<&'a str>) -> &'a str {
        self.changes
            .get(&field)
            .map_or(original.unwrap_or_default(), String::as_str)
    }

    pub(super) fn required(&self, field: Field) -> bool {
        field == Field::Id
            || (field == Field::Url && self.provider.as_ref().is_none_or(|p| p.base_url.is_some()))
    }

    pub(super) fn patch(&self) -> Result<ModelProviderConfigWriteParams, &'static str> {
        if self.provider.as_ref().is_some_and(|p| !p.can_edit) {
            return Err("This provider configuration is read-only.");
        }
        for (field, original) in self.fields() {
            if self.required(field) && self.value(field, original).trim().is_empty() {
                return Err(if field == Field::Id {
                    "Enter a provider ID."
                } else {
                    "Enter a base URL."
                });
            }
        }
        if let Some(key) = self.changes.get(&Field::Variable)
            && !key.is_empty()
        {
            let original_url = self.provider.as_ref().and_then(|p| p.base_url.as_deref());
            if self.value(Field::Url, original_url).trim().is_empty() {
                return Err("Enter a base URL to use this API key variable.");
            }
            if !(key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
            {
                return Err("Enter an environment variable name such as TEAM_API_KEY.");
            }
        }
        let changed = |field| {
            self.changes
                .get(&field)
                .map(|s| (!s.is_empty()).then(|| s.clone()))
        };
        let provider = self.provider.as_ref();
        let settings = match provider.map(|p| &p.settings) {
            None | Some(ProviderSettings::CustomGateway { .. }) => {
                let discover_models = match self.changes.get(&Field::Discover).map(String::as_str) {
                    Some("On") => Some(true),
                    Some("Off") => Some(false),
                    Some(_) => return Err("Select On or Off for model discovery."),
                    None => None,
                };
                ProviderSettingsPatch::CustomGateway(CustomGatewaySettingsParams {
                    provider_id: provider.map(|p| p.id.clone()),
                    new_id: self.changes.get(&Field::Id).cloned(),
                    name: self.changes.get(&Field::Name).cloned(),
                    group: changed(Field::Group),
                    account: changed(Field::Account),
                    discover_models,
                    base_url: changed(Field::Url),
                    env_key: changed(Field::Variable),
                    models: self.changes.get(&Field::Models).map(|value| {
                        value
                            .split(',')
                            .map(str::trim)
                            .filter(|id| !id.is_empty())
                            .map(str::to_owned)
                            .collect()
                    }),
                })
            }
            Some(ProviderSettings::Bedrock { .. }) => {
                ProviderSettingsPatch::Bedrock(BedrockSettingsParams {
                    provider_id: match provider.map(|p| p.id.as_str()) {
                        Some(AMAZON_BEDROCK_PROVIDER_ID) => BedrockProviderId::AmazonBedrock,
                        Some(AMAZON_BEDROCK_RUNTIME_PROVIDER_ID) => {
                            BedrockProviderId::AmazonBedrockRuntime
                        }
                        _ => return Err("Unrecognized Bedrock provider."),
                    },
                    profile: changed(Field::Profile),
                    region: changed(Field::Region),
                })
            }
            Some(ProviderSettings::Gcp { .. }) => ProviderSettingsPatch::Gcp(GcpSettingsParams {
                provider_id: GcpProviderId::Gcp,
                project_id: changed(Field::Project),
                location: changed(Field::Location),
                credential_file: changed(Field::Credentials),
            }),
            Some(ProviderSettings::OpenAi) => {
                return Err("This provider configuration is read-only.");
            }
        };
        Ok(ModelProviderConfigWriteParams { settings })
    }
}
