//! [ag] Ask Rex which connected client owns the pane.
use codex_config::types::TuiPromptSuggestionKey;
use codex_prompt_suggestions::AcceptKey;
use codex_prompt_suggestions::SuggestionKeys;
pub(crate) use codex_prompt_suggestions::SuggestionRequest;
use codex_prompt_suggestions::mobile_block_owner;
use crossterm::event::KeyCode;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub(crate) fn resolve_keys(
    configured: TuiPromptSuggestionKey,
    cancellation: CancellationToken,
) -> SuggestionKeys {
    let mut keys = SuggestionKeys::new(match configured {
        TuiPromptSuggestionKey::Auto => None,
        TuiPromptSuggestionKey::Space => Some(AcceptKey::Space),
        TuiPromptSuggestionKey::Right => Some(AcceptKey::Right),
        TuiPromptSuggestionKey::Tab => Some(AcceptKey::Tab),
    });
    refresh_owner(&mut keys, cancellation);
    keys
}

pub(crate) fn accepts(keys: &SuggestionKeys, code: KeyCode) -> bool {
    let key = match code {
        KeyCode::Tab => AcceptKey::Tab,
        KeyCode::Char(' ') => AcceptKey::Space,
        KeyCode::Right => AcceptKey::Right,
        _ => return false,
    };
    keys.accepts(key)
}

pub(crate) fn refresh_owner(keys: &mut SuggestionKeys, cancellation: CancellationToken) {
    if let Ok(block) = std::env::var("REX_BLOCK")
        && let Some(mobile) = keys.refresh(&block)
    {
        tokio::spawn(async move {
            let output = tokio::process::Command::new("rex")
                .args(["session", "inspect", &block, "--json", "--autostart=false"])
                .kill_on_drop(true)
                .output();
            tokio::select! {
                _ = cancellation.cancelled() => {}
                result = tokio::time::timeout(Duration::from_secs(1), output) => {
                    if let Ok(Ok(output)) = result
                        && output.status.success()
                        && let Ok(session) = serde_json::from_slice(&output.stdout)
                    {
                        mobile.store(mobile_block_owner(&session, &block), Ordering::Relaxed);
                    } else {
                        tracing::debug!("Rex could not confirm the pane owner. Only Tab accepts suggestions.");
                    }
                }
            }
        });
    }
}
