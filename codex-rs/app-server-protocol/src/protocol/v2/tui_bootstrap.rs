//! [ag] Initial state for one terminal attached to the local daemon.

use super::*;
use crate::JsonSchema;
use crate::TS;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;

impl ModelProviderSummary {
    pub fn eligible_for_picker(&self) -> bool {
        matches!(
            self.settings,
            ProviderSettings::OpenAi
                | ProviderSettings::CustomGateway {
                    auth: GatewayAuth::EnvironmentVariable { .. }
                        | GatewayAuth::ExternallyConfigured { env_key: Some(_) },
                }
        )
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub struct TuiBootstrapParams {
    pub cwd: String,
    pub include_layers: bool,
    /// Login may already have read the account for this connection.
    pub include_account: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub struct TuiBootstrapResponse {
    #[schemars(with = "Box<Nested<ConfigReadResponse>>")]
    pub settings: Box<ConfigReadResponse>,
    #[schemars(with = "Box<Nested<ConfigRequirementsReadResponse>>")]
    pub requirements: Box<ConfigRequirementsReadResponse>,
    #[schemars(with = "Option<Nested<GetAccountResponse>>")]
    pub account: Option<GetAccountResponse>,
    #[schemars(with = "Nested<HooksListResponse>")]
    pub hooks: HooksListResponse,
    #[schemars(with = "Nested<CollaborationModeListResponse>")]
    pub modes: CollaborationModeListResponse,
    #[schemars(with = "Nested<ModelProviderListResponse>")]
    pub providers: ModelProviderListResponse,
    #[schemars(with = "Nested<ModelListResponse>")]
    pub models: ModelListResponse,
    /// A missing entry means the picker still needs to request this catalog.
    #[schemars(with = "BTreeMap<String, Nested<ModelListResponse>>")]
    pub ready: BTreeMap<String, ModelListResponse>,
}

// Schemars otherwise declares each nested response a second time without its
// top-level title. Inline those responses and retain their shared field types.
#[cfg(test)]
struct Nested<T>(std::marker::PhantomData<T>);

#[cfg(test)]
impl<T: JsonSchema> JsonSchema for Nested<T> {
    fn is_referenceable() -> bool {
        false
    }

    fn schema_name() -> String {
        T::schema_name()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        T::json_schema(generator)
    }
}
