//! Exercises automatic titles and bare /rename in a terminal.

use super::focus_palette::PtyCodex;
use super::focus_palette::write_test_config;
use anyhow::Result;
use core_test_support::responses;
use std::io::Write;
use std::time::Duration;
use std::time::Instant;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn automatic_title_after_continue_anyway() -> Result<()> {
    core_test_support::skip_if_no_network!(Ok(()));
    let workspace = tempfile::tempdir()?;
    let cwd = workspace.path().canonicalize()?;
    let home = tempfile::tempdir()?;
    write_test_config(home.path(), &cwd)?;
    let skill = home.path().join("skills/ping");
    std::fs::create_dir_all(skill.join("agents"))?;
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: ping\ndescription: Ping a service.\n---\nCheck the service.\n",
    )?;
    std::fs::write(
        skill.join("agents/openai.yaml"),
        "dependencies:
  tools:
    - type: mcp
      value: ping
      transport: streamable_http
      url: http://127.0.0.1:1/mcp
",
    )?;

    let (_server, mut terminal) = start_title_chat(&cwd, home, "$ping the service").await?;
    terminal.wait_for_screen("Continue anyway")?;
    // Startup can drain pending input after it first draws the installation prompt.
    let deadline = Instant::now() + Duration::from_secs(/*secs*/ 30);
    while terminal.screen_contains("1 unanswered") {
        anyhow::ensure!(Instant::now() < deadline, "installation prompt stayed open");
        terminal.write_input(b"2")?;
        terminal.read_output(Duration::from_millis(/*millis*/ 50))?;
    }
    terminal.wait_for_screen("answer: Continue anyway")?;
    terminal.wait_for_screen("Foreground turn completed")?;
    terminal.wait_for_screen("check-service-health-status")?;
    assert!(
        !terminal.screen_contains("temporary structured threads cannot request"),
        "{}",
        terminal.screen_contents()
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ag_bare_rename_updates_the_status_line_with_one_enter() -> Result<()> {
    core_test_support::skip_if_no_network!(Ok(()));
    let workspace = tempfile::tempdir()?;
    let cwd = workspace.path().canonicalize()?;
    let home = tempfile::tempdir()?;
    write_test_config(home.path(), &cwd)?;
    let (_server, mut terminal) = start_title_chat(&cwd, home, "Check the service").await?;
    terminal.wait_for_screen("Foreground turn completed")?;
    terminal.wait_for_screen("check-service-health-status")?;
    terminal.write_input(b"/rename")?;
    terminal.wait_for_screen("/rename")?;
    terminal.write_input(b"\r")?;
    terminal.wait_for_screen("debug-service-health-check-failure")?;
    for step in 2..=5 {
        let prompt = format!("Check login step {step}");
        terminal.write_input(format!("\x1b[200~{prompt}\x1b[201~").as_bytes())?;
        terminal.wait_for_screen(&prompt)?;
        terminal.write_input(b"\r")?;
        terminal.wait_for_screen(&format!("Finished login step {step}"))?;
    }
    terminal.wait_for_screen("fix-login-timeout")?;
    Ok(())
}

async fn start_title_chat(
    cwd: &std::path::Path,
    home: tempfile::TempDir,
    prompt: &str,
) -> Result<(wiremock::MockServer, PtyCodex)> {
    let server = responses::start_mock_server().await;
    responses::mount_response_handler(&server, |request| {
        let user = request.message_input_texts("user");
        let text = user.last().map(String::as_str).unwrap_or_default();
        let reply;
        let body = request.body_json();
        let title = &body["text"]["format"]["schema"]["properties"]["title"];
        let (id, message) = if title["pattern"].is_string() {
            if text.contains("Current title: \"debug-service-health-check-failure\"") {
                ("review", r#"{"title":"fix-login-timeout"}"#)
            } else if text.contains("current task") {
                (
                    "rename",
                    r#"{"title":"debug-service-health-check-failure"}"#,
                )
            } else {
                ("title", r#"{"title":"check-service-health-status"}"#)
            }
        } else if let Some(step) = text.strip_prefix("Check login step ") {
            reply = format!("Finished login step {step}");
            (step, reply.as_str())
        } else {
            ("foreground", "Foreground turn completed")
        };
        responses::sse_response(responses::sse(vec![
            responses::ev_assistant_message(id, message),
            responses::ev_completed(id),
        ]))
    })
    .await;
    let mut config = std::fs::OpenOptions::new()
        .append(true)
        .open(home.path().join("config.toml"))?;
    writeln!(
        config,
        "[[model_providers]]
id = 'test'
name = 'Mock'
base_url = '{}/v1'
wire_api = 'responses'

[tui]
suggestions.automatic = false
status_line = ['thread-title']",
        server.uri(),
    )?;
    let terminal = PtyCodex::start(
        cwd,
        home,
        &[
            "--no-daemon",
            "-c",
            "model_provider='test'",
            "-c",
            "approval_policy='on-request'",
            prompt,
        ],
    )?;
    Ok((server, terminal))
}
