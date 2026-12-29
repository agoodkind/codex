//! [ag] Verify the instructions that each provider receives after a switch.
use super::*;
use app_test_support::MockResponsesConfig;
use codex_app_server_protocol::ThreadSettingsUpdateParams;
use codex_app_server_protocol::ThreadSettingsUpdateResponse;
use pretty_assertions::assert_eq;
use test_case::test_case;

#[test_case(true ; "enabled")]
#[test_case(false ; "disabled")]
#[tokio::test]
async fn ag_git_attribution_follows_the_selected_provider(enabled: bool) -> Result<()> {
    skip_if_no_network!(Ok(()));
    let server = responses::start_mock_server().await;
    let requests = responses::mount_sse_sequence(
        &server,
        ["first", "second", "third", "fourth"]
            .into_iter()
            .map(create_final_assistant_message_sse_response)
            .collect::<Result<Vec<_>>>()?,
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/backend-api/wham/settings/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "commit_attribution_enabled": enabled,
        })))
        .mount(&server)
        .await;
    let home = TempDir::new()?;
    let models = r#"env_key = "TEST_PROVIDER_KEY"
discover_models = false
models = [{id="mock-model"}]"#;
    MockResponsesConfig::new(&server.uri())
        .with_root_config(&format!(
            "chatgpt_base_url = \"{}/backend-api\"",
            server.uri()
        ))
        .with_provider_config(models)
        .with_extra_config(&format!(
            r#"
[model_providers.gemini]
name = "Gemini"
base_url = "{}/v1"
git_co_author = "Gemini <gemini-code-assist@google.com>"
{models}
"#,
            server.uri()
        ))
        .write(home.path())?;
    write_chatgpt_auth(
        home.path(),
        ChatGptAuthFixture::new("chatgpt-token").account_id("workspace"),
        AuthCredentialsStoreMode::File,
    )?;
    let app = || {
        TestAppServer::builder()
            .with_codex_home(home.path())
            .with_env_overrides(&[
                ("OPENAI_API_KEY", None),
                ("CODEX_ACCESS_TOKEN", None),
                ("TEST_PROVIDER_KEY", Some("provider-fixture")),
            ])
    };
    let mut client = app().build_initialized().await?;
    let start = client
        .send_thread_start_request_with_auto_env(ThreadStartParams::default())
        .await?;
    let ThreadStartResponse { thread, .. } = read_response(&mut client, start).await?;
    run_turn(&mut client, &thread.id, "Start").await?;
    let select = |provider: &str| ThreadSettingsUpdateParams {
        thread_id: thread.id.clone(),
        model_provider: Some(provider.to_owned()),
        model: Some("mock-model".to_owned()),
        ..Default::default()
    };
    let update = client
        .send_thread_settings_update_request(select("gemini"))
        .await?;
    let _: ThreadSettingsUpdateResponse = read_response(&mut client, update).await?;
    run_turn(&mut client, &thread.id, "Switch").await?;
    client.shutdown_gracefully().await?;
    let mut client = app().build_initialized().await?;
    let resume = client
        .send_thread_resume_request(ThreadResumeParams {
            thread_id: thread.id.clone(),
            ..Default::default()
        })
        .await?;
    let _: ThreadResumeResponse = read_response(&mut client, resume).await?;
    run_turn(&mut client, &thread.id, "Resume").await?;
    let update = client
        .send_thread_settings_update_request(select("mock_provider"))
        .await?;
    let _: ThreadSettingsUpdateResponse = read_response(&mut client, update).await?;
    run_turn(&mut client, &thread.id, "Switch back").await?;

    let gemini = "Co-authored-by: Gemini <gemini-code-assist@google.com>";
    let requests = requests.requests();
    assert_eq!(requests.len(), 4);
    for (request, expected) in
        requests
            .iter()
            .zip([COMMIT_ATTRIBUTION, gemini, gemini, COMMIT_ATTRIBUTION])
    {
        let text = request.message_input_texts("developer").join("\n");
        let latest = text
            .rsplit("<git_attribution>")
            .next()
            .unwrap()
            .split("</git_attribution>")
            .next()
            .unwrap();
        assert_eq!(
            latest.matches("Co-authored-by:").count(),
            usize::from(enabled)
        );
        assert_eq!(latest.contains(expected), enabled);
        assert_eq!(latest.contains(PR_ATTRIBUTION), enabled);
    }
    Ok(())
}
