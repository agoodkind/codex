//! [ag] The SDK's container provider only reads the process environment.
use aws_credential_types::Credentials as SessionKeys;
use aws_credential_types::provider::ProvideCredentials;
use aws_credential_types::provider::error::CredentialsError;
use aws_credential_types::provider::future::ProvideCredentials as SessionFuture;
use aws_smithy_types::DateTime;
use aws_smithy_types::date_time::Format;
use codex_http_client::ClientRouteClass;
use codex_http_client::HttpClient;
use codex_http_client::HttpClientBuilder;
use codex_http_client::HttpClientFactory;
use codex_http_client::RouteAwareClientPool;
use codex_launch_environment::EnvironmentSnapshot;
use http::HeaderValue;
use std::fmt;
use std::net::IpAddr;
use std::time::Duration;
use url::Host;
use url::Url;

pub(crate) struct ContainerProvider {
    client: HttpClient,
    endpoint: Option<Url>,
    token_file: Option<String>,
    token: Option<String>,
}

impl fmt::Debug for ContainerProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContainerProvider").finish_non_exhaustive()
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Session {
    access_key_id: String,
    secret_access_key: String,
    #[serde(alias = "SessionToken")]
    token: String,
    #[serde(alias = "ExpiresAt")]
    expiration: String,
    account_id: Option<String>,
}

impl ContainerProvider {
    pub(crate) fn new(environment: &EnvironmentSnapshot, factory: &HttpClientFactory) -> Self {
        let vars = environment.vars();
        // A relative URI can only select a path at the ECS metadata address.
        let endpoint = match vars.get("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI") {
            Some(path) => Url::parse(&format!(
                "http://169.254.170.2/{}",
                path.trim_start_matches('/')
            ))
            .ok(),
            None => vars
                .get("AWS_CONTAINER_CREDENTIALS_FULL_URI")
                .and_then(|uri| Url::parse(uri).ok()),
        };
        let builder = HttpClientBuilder::new()
            .without_redirects()
            .without_request_logging()
            .connect_timeout(Duration::from_secs(2));
        Self {
            client: RouteAwareClientPool::with_builder(
                factory.clone(),
                ClientRouteClass::Auth,
                builder,
            )
            .into_client(),
            endpoint,
            token_file: vars.get("AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE").cloned(),
            token: vars.get("AWS_CONTAINER_AUTHORIZATION_TOKEN").cloned(),
        }
    }

    async fn load(&self) -> Result<SessionKeys, CredentialsError> {
        let invalid =
            || CredentialsError::invalid_configuration("Invalid AWS container credential endpoint");
        let mut url = self.endpoint.clone().ok_or_else(invalid)?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(invalid());
        }
        // Use the validated address for HTTP to avoid a second DNS lookup.
        let host = match url.scheme() {
            "https" => None,
            "http" => {
                let address = metadata_address(&url).await.ok_or_else(invalid)?;
                let host = url[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
                url.set_ip_host(address).map_err(|_| invalid())?;
                Some(host)
            }
            _ => return Err(invalid()),
        };
        let mut request = self
            .client
            .get(url)
            .timeout(Duration::from_secs(5))
            .header(http::header::ACCEPT, "application/json");
        if let Some(host) = host {
            request = request.header(http::header::HOST, host);
        }
        let token = match &self.token_file {
            Some(path) => Some(
                tokio::fs::read(path)
                    .await
                    .map_err(CredentialsError::provider_error)?,
            ),
            None => self.token.as_ref().map(|value| value.as_bytes().to_vec()),
        };
        if let Some(value) = token {
            let mut header =
                HeaderValue::from_bytes(&value).map_err(CredentialsError::invalid_configuration)?;
            header.set_sensitive(true);
            request = request.header(http::header::AUTHORIZATION, header);
        }
        let response = request.send().await.map_err(|error| match error {
            codex_http_client::HttpError::Policy(denied) => {
                CredentialsError::provider_error(denied)
            }
            _ => CredentialsError::provider_error("AWS container credential request failed"),
        })?;
        if !response.status().is_success() {
            return Err(CredentialsError::provider_error(
                "AWS container credential endpoint rejected the request",
            ));
        }
        let malformed =
            || CredentialsError::provider_error("Invalid AWS container credential response");
        let session: Session = response.json().await.map_err(|_| malformed())?;
        let expiry = DateTime::from_str(&session.expiration, Format::DateTime)
            .map_err(|_| malformed())?
            .try_into()
            .map_err(|_| malformed())?;
        let mut builder = SessionKeys::builder()
            .access_key_id(session.access_key_id)
            .secret_access_key(session.secret_access_key)
            .session_token(session.token)
            .expiry(expiry)
            .provider_name("EcsContainer");
        builder.set_account_id(session.account_id.map(Into::into));
        Ok(builder.build())
    }
}

impl ProvideCredentials for ContainerProvider {
    fn provide_credentials<'a>(&'a self) -> SessionFuture<'a>
    where
        Self: 'a,
    {
        SessionFuture::new(self.load())
    }
}

// Match the AWS SDK's loopback and ECS/EKS address restrictions for plain HTTP.
async fn metadata_address(url: &Url) -> Option<IpAddr> {
    let address = match url.host()? {
        Host::Ipv4(ip) => IpAddr::V4(ip),
        Host::Ipv6(ip) => IpAddr::V6(ip),
        Host::Domain(domain) => {
            let mut addresses = tokio::net::lookup_host((domain, 80)).await.ok()?;
            let first = addresses.next()?.ip();
            if !addresses.all(|address| allowed_address(address.ip())) {
                return None;
            }
            first
        }
    };
    allowed_address(address).then_some(address)
}

fn allowed_address(ip: IpAddr) -> bool {
    ip.is_loopback()
        || matches!(
            ip.to_string().as_str(),
            "169.254.170.2" | "169.254.170.23" | "fd00:ec2::23"
        )
}
