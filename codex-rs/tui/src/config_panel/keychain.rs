//! [ag] Offer access to pending MCP logins before starting the TUI or from Configuration.

use crate::app_event::AppEvent;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;
use crate::bottom_pane::popup_consts::picker_hint_line_for_keymap;
use crate::keymap::ListKeymap;
use codex_config::types::OAuthCredentialsStoreMode;
use codex_rmcp_client::keychain::AccessChoice;
use codex_rmcp_client::keychain::request_access;
use std::io;
use std::io::BufRead;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

const CHOICES: [(&str, AccessChoice); 3] = [
    ("Proceed", AccessChoice::Proceed),
    ("Ask next time", AccessChoice::Later),
    ("Don't ask again", AccessChoice::Never),
];

pub(crate) fn uses_keychain(mode: OAuthCredentialsStoreMode) -> bool {
    matches!(
        mode,
        OAuthCredentialsStoreMode::Auto | OAuthCredentialsStoreMode::Keyring
    )
}

fn choose(mut input: impl BufRead, mut output: impl Write) -> io::Result<AccessChoice> {
    writeln!(output, "Use existing Codex logins?\n")?;
    writeln!(
        output,
        "macOS will ask whether agoodkind-codex can use saved MCP logins."
    )?;
    writeln!(
        output,
        "These may include OpenAI Codex logins. Declining still allows separate logins.\n"
    )?;
    for (index, (label, _)) in CHOICES.iter().enumerate() {
        writeln!(output, "{}. {label}", index + 1)?;
    }
    write!(output, "Choose an option [2]: ")?;
    output.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    match line.trim() {
        "1" => Ok(AccessChoice::Proceed),
        "3" => Ok(AccessChoice::Never),
        _ => Ok(AccessChoice::Later),
    }
}

pub(crate) async fn offer_at_startup(home: &Path, mode: OAuthCredentialsStoreMode) {
    // Startup recovery can retry terminal initialization in this process.
    static CHECKED: AtomicBool = AtomicBool::new(false);
    if !uses_keychain(mode) || CHECKED.swap(true, Ordering::Relaxed) {
        return;
    }
    if let Some(notice) = check_access(home.to_path_buf(), None).await
        && let Err(error) = writeln!(io::stderr().lock(), "{notice}")
    {
        tracing::warn!(%error, "Could not display the Keychain notice");
    }
}

async fn check_access(home: PathBuf, selection: Option<AccessChoice>) -> Option<String> {
    let result = tokio::task::spawn_blocking(move || {
        request_access(&home, selection.is_some(), || match selection {
            Some(choice) => Ok(choice),
            None => choose(io::stdin().lock(), io::stderr().lock()),
        })
    })
    .await;
    match result {
        Ok(Ok(notice)) => notice,
        Ok(Err(error)) => Some(format!("Could not request Keychain access: {error:#}")),
        Err(error) => Some(format!("Could not run the Keychain check: {error}")),
    }
}

pub(crate) fn picker(home: PathBuf, keymap: &ListKeymap) -> SelectionViewParams {
    SelectionViewParams {
        title: Some("Keychain access".into()),
        subtitle: Some(
            "Proceed requests access to saved MCP logins and resumes sharing with OpenAI Codex."
                .into(),
        ),
        footer_hint: Some(picker_hint_line_for_keymap(keymap)),
        initial_selected_idx: Some(1),
        allow_input_when_disconnected: true,
        items: CHOICES
            .into_iter()
            .map(|(label, choice)| {
                let home = home.clone();
                SelectionItem {
                    name: label.into(),
                    actions: vec![Box::new(move |tx| {
                        let home = home.clone();
                        let tx = tx.clone();
                        tokio::spawn(async move {
                            if let Some(notice) = check_access(home, Some(choice)).await {
                                tx.send(AppEvent::KeychainAccessFinished(notice));
                            }
                        });
                    })],
                    dismiss_on_select: true,
                    ..Default::default()
                }
            })
            .collect(),
        ..SelectionViewParams::picker()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[tokio::test]
    async fn ag_keychain_picker_defaults_to_postponing_the_request() -> anyhow::Result<()> {
        use crate::app_event_sender::AppEventSender;
        use crate::bottom_pane::BottomPaneView;
        use crate::bottom_pane::ListSelectionView;
        use crate::keymap::RuntimeKeymap;
        use crossterm::event::KeyCode;
        use tokio::sync::mpsc::unbounded_channel;

        let home = tempfile::tempdir()?;
        let keymap = RuntimeKeymap::default_list();
        let (tx, mut rx) = unbounded_channel();
        let mut view = ListSelectionView::new(
            picker(home.path().to_path_buf(), &keymap),
            AppEventSender::new(tx),
            keymap,
        );
        view.handle_key_event(KeyCode::Enter.into());
        drop(view);
        let Some(AppEvent::KeychainAccessFinished(message)) = rx.recv().await else {
            anyhow::bail!("The picker did not report a Keychain preference.");
        };
        assert_eq!(
            message,
            request_access(
                home.path(),
                /*manual*/ true,
                || Ok(AccessChoice::Later)
            )?
            .expect("manual choice")
        );
        Ok(())
    }

    #[test]
    fn ag_startup_requires_explicit_consent_for_keychain_access() -> io::Result<()> {
        for (input, expected) in [
            ("1\n", AccessChoice::Proceed),
            ("2\n", AccessChoice::Later),
            ("3\n", AccessChoice::Never),
            ("\n", AccessChoice::Later),
            ("", AccessChoice::Later),
            ("invalid\n", AccessChoice::Later),
        ] {
            assert_eq!(choose(input.as_bytes(), io::sink())?, expected);
        }
        Ok(())
    }
}
