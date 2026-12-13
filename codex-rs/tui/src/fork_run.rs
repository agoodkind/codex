// [ag] Look up the latest release build only when the user clicks Run.
use crate::app_event::AppEvent;
use crate::app_event_sender::AppEventSender;
use crate::history_cell::new_error_event;
use std::io;
use std::process::Output;
use tokio::process::Command;

pub(crate) const ACTION: &str = "codex://fork/latest-build";
pub(crate) const RUN_PREFIX: &str = "https://github.com/agoodkind/codex/actions/runs/";

pub(crate) fn open(tx: AppEventSender) {
    tokio::spawn(async move {
        tx.send(lookup(async |mut command| command.output().await).await);
    });
}

async fn lookup(run: impl AsyncFnOnce(Command) -> io::Result<Output>) -> AppEvent {
    let mut command = Command::new("gh");
    command.args([
        "run",
        "list",
        "-R",
        "agoodkind/codex",
        "--workflow",
        "fork-release.yml",
        "--branch",
        "main",
        "--event",
        "push",
        "--limit",
        "1",
        "--json",
        "url",
        "--jq",
        include_str!("../assets/latest_run.jq").trim(),
    ]);
    let error =
        |message: &str| AppEvent::InsertHistoryCell(Box::new(new_error_event(message.to_owned())));
    let output = match run(command).await {
        Ok(output) => output,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return error("Install GitHub CLI (gh) to open the latest Codex build.");
        }
        Err(err) => return error(&format!("Could not start gh. {err}")),
    };
    if !output.status.success() {
        return error(
            "GitHub CLI could not list Codex builds. Check gh auth status and try again.",
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let url = stdout.trim();
    if url.is_empty() || url == "null" {
        return error("GitHub did not return a release build for main.");
    }
    if !url
        .strip_prefix(RUN_PREFIX)
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return error("GitHub CLI returned an invalid Codex build URL.");
    }
    AppEvent::OpenUrlInBrowser {
        url: url.to_owned(),
    }
}

#[cfg(all(test, unix))]
#[path = "fork_run_tests.rs"]
mod tests;
