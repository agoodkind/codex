//! [ag] Exercise the real MCP connection over in-memory streams.

use super::*;
use crate::connection_manager::tests::create_ready_async_managed_client;
use anyhow::bail;
use codex_rmcp_client::InProcessTransportFactory;
use codex_rmcp_client::RmcpClient;
use futures::FutureExt;
use futures::future::BoxFuture;
use pretty_assertions::assert_eq;
use rmcp::ErrorData as McpError;
use rmcp::RoleServer;
use rmcp::ServerHandler;
use rmcp::ServiceExt;
use rmcp::model::ClientCapabilities;
use rmcp::model::GetPromptRequestParams;
use rmcp::model::GetPromptResponse;
use rmcp::model::GetPromptResult;
use rmcp::model::GetSkillRequestParams;
use rmcp::model::GetSkillResult;
use rmcp::model::Implementation;
use rmcp::model::InitializeRequestParams;
use rmcp::model::ListPromptsResult;
use rmcp::model::ListSkillsResult;
use rmcp::model::PaginatedRequestParams;
use rmcp::model::Prompt;
use rmcp::model::PromptArgument;
use rmcp::model::PromptMessage;
use rmcp::model::ReadResourceRequestParams;
use rmcp::model::ReadResourceResponse;
use rmcp::model::ReadResourceResult;
use rmcp::model::ResourceContents;
use rmcp::model::Role;
use rmcp::model::ServerCapabilities;
use rmcp::model::ServerConfig;
use rmcp::model::Skill;
use rmcp::model::SkillFrontmatter;
use rmcp::model::SkillResource;
use rmcp::model::SkillResources;
use rmcp::service::RequestContext;
use sha2::Digest;
use sha2::Sha256;
use std::sync::Arc;
use tokio::io::DuplexStream;

const URI: &str = "skill://docs/pdf/SKILL.md";
const EXAMPLE: &str = "skill://docs/pdf/example.md";
const SKILL: &str = "---\nname: pdf\ndescription: Read PDFs\n---\nRead example.md";

struct Server;

fn pdf_skill() -> Skill {
    let file = |uri: &str, text: &str| {
        SkillResource::new(
            uri,
            format!("sha256:{:x}", Sha256::digest(text.as_bytes())),
            text.len() as u64,
        )
    };
    Skill::new(
        URI,
        SkillFrontmatter::new("pdf", "Read PDFs"),
        SkillResources::Files(vec![file(URI, SKILL), file(EXAMPLE, "original")]),
    )
}

impl InProcessTransportFactory for Server {
    fn open(&self) -> BoxFuture<'static, std::io::Result<DuplexStream>> {
        async {
            let (client, server) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                Server.serve(server).await.unwrap().waiting().await.unwrap();
            });
            Ok(client)
        }
        .boxed()
    }
}

impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        let caps = ServerCapabilities::builder()
            .enable_prompts()
            .enable_resources()
            .enable_skills()
            .build();
        ServerConfig::new(caps)
    }

    async fn list_prompts(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpError> {
        if params.and_then(|p| p.cursor).is_none() {
            let mut result = ListPromptsResult::with_all_items(Vec::new());
            result.next_cursor = Some("page-two".into());
            return Ok(result);
        }
        Ok(ListPromptsResult::with_all_items(vec![Prompt::new(
            "review",
            Some("Review a change"),
            Some(vec![PromptArgument::new("pr").with_required(true)]),
        )]))
    }

    async fn get_prompt(
        &self,
        params: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpError> {
        context.peer.notify_prompt_list_changed().await.unwrap();
        let args = params.arguments.unwrap();
        Ok(GetPromptResult::new(vec![
            PromptMessage::new_text(Role::Assistant, "Review instructions"),
            PromptMessage::new_text(
                Role::User,
                format!("{} {}", params.name, args["pr"].as_str().unwrap()),
            ),
        ])
        .into())
    }

    async fn list_skills(
        &self,
        params: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListSkillsResult, McpError> {
        if let Some(cursor) = params.and_then(|params| params.cursor) {
            assert_eq!(cursor, "next");
            return Ok(ListSkillsResult::with_all_items(vec![pdf_skill()]));
        }
        let mut first = ListSkillsResult::with_all_items(Vec::new());
        first.next_cursor = Some("next".into());
        Ok(first)
    }

    async fn get_skill(
        &self,
        params: GetSkillRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<GetSkillResult, McpError> {
        assert_eq!(params.uri, URI);
        Ok(GetSkillResult::new(pdf_skill()))
    }

    async fn read_resource(
        &self,
        params: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        let text = if params.uri == URI { SKILL } else { "modified" };
        Ok(ReadResourceResult::new(vec![ResourceContents::text(text, params.uri)]).into())
    }
}

async fn client() -> Result<McpResourceClient> {
    let mut ready = create_ready_async_managed_client(Vec::new()).await;
    let mut client = ready.client().await?;
    client.client = Arc::new(RmcpClient::new_in_process_client(Arc::new(Server)).await?);
    let info = client
        .client
        .initialize(
            InitializeRequestParams::new(
                ClientCapabilities::default(),
                Implementation::new("test", "1"),
            ),
            None,
            Box::new(|_, _| async { bail!("Unexpected elicitation") }.boxed()),
        )
        .await?;
    *ready.server_capabilities.lock().unwrap() = Some(json!(info.capabilities));
    ready.client = futures::future::ready(Ok(client)).boxed().shared();
    let mut connections = crate::connection_manager::McpConnectionSet::empty(true);
    connections.insert_test_client("docs", ready);
    let runtime = crate::McpRuntime::with_test_connections(connections);
    Ok(McpResourceClient::new(Arc::new(runtime)))
}

#[tokio::test(start_paused = true)]
async fn ag_prompt_pages_preserve_parameters_and_assistant_messages() -> Result<()> {
    let client = client().await?;
    let entries = client.list_commands().await?;
    assert!(entries.contains(&json!({
        "server":"docs", "name":"review", "description":"Review a change",
        "skillUri":null, "arguments":[{"name":"pr","required":true}]
    })));
    let args = HashMap::from([("pr".to_owned(), "57".to_owned())]);
    let mut changes = crate::subscribe_command_changes();
    let text = client.resolve_command("docs", "review", None, args).await?;
    assert_eq!(text, "Review instructions\n\nreview 57");
    tokio::time::timeout(Duration::from_secs(1), changes.changed()).await??;
    Ok(())
}

#[tokio::test]
async fn ag_mcp_skill_rejects_modified_supporting_files() -> Result<()> {
    let client = client().await?;
    let entries = client.list_commands().await?;
    assert!(entries.iter().any(|entry| entry["skillUri"] == URI));
    let content = client
        .resolve_command("docs", "pdf", Some(URI), HashMap::new())
        .await?;
    assert!(content.ends_with(SKILL));
    let connections = client.runtime.latest_connections();
    let error = connections
        .read_resource(
            &crate::McpServerKey::unscoped("docs"),
            ReadResourceRequestParams::new(EXAMPLE),
        )
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("does not match its manifest"));
    Ok(())
}
