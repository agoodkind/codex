//! [ag] Find a single open pull request for a GitHub branch.
use super::Key;
use super::Review;
use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use codex_http_client::ClientRouteClass;
use codex_http_client::HttpClientBuilder;
use codex_http_client::HttpClientFactory;
use serde_json::Value;
use serde_json::json;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const API: &str = "https://api.github.com";
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
pub(super) enum Reply {
    Found(Option<Review>),
    Limited(i64),
}

impl Review {
    pub(super) fn valid(&self) -> bool {
        let Some(path) = self.url.strip_prefix("https://github.com/") else {
            return false;
        };
        let pieces = path.split('/').collect::<Vec<_>>();
        let [owner, repo, "pull", number] = pieces.as_slice() else {
            return false;
        };
        [owner, repo].into_iter().all(|s| {
            !matches!(*s, "" | "." | "..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }) && number.parse::<u64>().is_ok_and(|n| n > 0)
            && !self.title.trim().is_empty()
    }
}

pub(super) fn parse(key: &Key, body: &Value, public: bool) -> Result<Reply> {
    let (rows, repo, branch, link) = if public {
        (body, "/head/repo/full_name", "/head/ref", "html_url")
    } else {
        (
            &body["data"]["repository"]["ref"]["associatedPullRequests"]["nodes"],
            "/headRepository/nameWithOwner",
            "/headRefName",
            "url",
        )
    };
    let [row] = rows
        .as_array()
        .context("Missing GitHub pull request list")?
        .as_slice()
    else {
        return Ok(Reply::Found(None));
    };
    if !row
        .pointer(repo)
        .and_then(Value::as_str)
        .is_some_and(|repo| repo.eq_ignore_ascii_case(&key.repo))
        || row.pointer(branch).and_then(Value::as_str) != Some(&key.branch)
    {
        return Ok(Reply::Found(None));
    }
    let review = Review {
        url: row[link]
            .as_str()
            .context("Missing GitHub pull request URL")?
            .to_owned(),
        title: row["title"]
            .as_str()
            .context("Missing GitHub pull request title")?
            .trim()
            .to_owned(),
    };
    anyhow::ensure!(review.valid(), "Invalid GitHub pull request");
    Ok(Reply::Found(Some(review)))
}

async fn login() -> Result<Option<String>> {
    let output = tokio::time::timeout(
        TIMEOUT,
        Command::new("gh")
            .args(["auth", "token", "--hostname", "github.com"])
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env("GH_PROMPT_DISABLED", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("GitHub CLI login check timed out")?;
    match output {
        Ok(out) if out.status.success() => Ok(String::from_utf8(out.stdout)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())),
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(super) async fn lookup(factory: &HttpClientFactory, key: &Key) -> Result<Reply> {
    let client = HttpClientBuilder::new()
        .without_request_logging()
        .without_redirects()
        .build_respecting_outbound_proxy_policy(factory, API, ClientRouteClass::Other)
        .map_err(|_| anyhow::anyhow!("Cannot create GitHub HTTP client"))?;
    let (owner, repo) = key
        .repo
        .split_once('/')
        .context("Invalid GitHub repository")?;
    let env = ["GH_TOKEN", "GITHUB_TOKEN"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|s| !s.is_empty()));
    with_login(env, login, |token| {
        request(&client, key, owner, repo, token)
    })
    .await
}

async fn request(
    client: &codex_http_client::HttpClient,
    key: &Key,
    owner: &str,
    repo: &str,
    token: Option<String>,
) -> Result<Option<Reply>> {
    let request = if let Some(token) = &token {
        client.post(format!("{API}/graphql")).bearer_auth(token).json(&json!({
                "query": include_str!("../../../assets/push-reviews.graphql"),
                "variables": {"owner": owner, "repo": repo, "branch": format!("refs/heads/{}", key.branch)}
            }))
    } else {
        let mut url = url::Url::parse(&format!("{API}/repos/{}/pulls", key.repo))?;
        url.query_pairs_mut()
            .append_pair("state", "open")
            .append_pair("head", &format!("{owner}:{}", key.branch))
            .append_pair("per_page", "2");
        client.get(url)
    };
    let response = request
        .header("User-Agent", "codex-tui")
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("GitHub request failed"))?;
    let status = response.status().as_u16();
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|s| s.to_str().ok())?
            .parse::<i64>()
            .ok()
    };
    let retry = header("retry-after");
    let reset = header("x-ratelimit-reset");
    let exhausted = header("x-ratelimit-remaining") == Some(0);
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    let errors = body["errors"].as_array();
    let limited = errors.is_some_and(|list| list.iter().any(|e| e["type"] == "RATE_LIMITED"));
    if limited
        || status == 429
        || retry.is_some()
        || (status == 403
            && (exhausted
                || body["message"]
                    .as_str()
                    .is_some_and(|s| s.contains("rate limit"))))
    {
        let now = chrono::Utc::now().timestamp();
        return Ok(Some(Reply::Limited(
            retry.map(|s| now + s).or(reset).unwrap_or(now + 60),
        )));
    }
    if matches!(status, 401 | 403 | 404)
        || errors.is_some_and(|list| {
            list.iter()
                .any(|e| e["type"] == "FORBIDDEN" || e["type"] == "NOT_FOUND")
        })
    {
        return Ok(None);
    }
    if status != 200 || errors.is_some() {
        bail!("GitHub could not list pull requests (HTTP {status})");
    }
    parse(key, &body, token.is_none()).map(Some)
}

pub(super) async fn with_login<
    F: Future<Output = Result<Option<Reply>>> + Send,
    G: Future<Output = Result<Option<String>>> + Send,
>(
    env: Option<String>,
    stored: impl FnOnce() -> G + Send,
    request: impl Fn(Option<String>) -> F + Send,
) -> Result<Reply> {
    if let Some(token) = env.as_deref()
        && let Some(reply) = request(Some(token.to_owned())).await?
    {
        return Ok(reply);
    }
    if let Some(token) = stored().await?
        && Some(&token) != env.as_ref()
        && let Some(reply) = request(Some(token)).await?
    {
        return Ok(reply);
    }
    request(None)
        .await?
        .context("GitHub repository unavailable")
}
