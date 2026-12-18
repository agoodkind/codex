//! [ag] Only the foreground terminal can ask for permission to use MCP credentials.

use std::collections::BTreeSet;
use std::fs::File;
use std::fs::OpenOptions;
use std::fs::TryLockError;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;
use codex_keyring_store::CredentialStoreError;
use codex_keyring_store::DefaultKeyringStore;
use codex_keyring_store::KeyringStore;
use codex_keyring_store::SilentKeyringStore;
use codex_keyring_store::is_interaction_required;
use codex_secrets::LocalSecretsNamespace;
use codex_secrets::compute_keyring_account;
use serde::Deserialize;
use serde::Serialize;
use tempfile::NamedTempFile;

use crate::oauth::FORK_KEYRING_SERVICE;
use crate::oauth::KEYRING_SERVICE;

const STATE: &str = "agoodkind-mcp-keychain.json";

// [ag] Register a request only when macOS says this operation needs permission.
#[derive(Clone, Copy, Debug)]
pub(crate) struct McpKeyringStore;

impl McpKeyringStore {
    fn observe<T>(
        service: &str,
        account: &str,
        result: Result<T, CredentialStoreError>,
    ) -> Result<T, CredentialStoreError> {
        if let Err(error) = &result
            && is_interaction_required(error)
        {
            let item = match service {
                KEYRING_SERVICE => Item::Direct(account.to_owned()),
                FORK_KEYRING_SERVICE => Item::ForkDirect(account.to_owned()),
                // The encrypted OpenAI file uses one key for multiple servers.
                // Its reader records the affected server before requesting access.
                "codex" => return result,
                "agoodkind-codex" => Item::ForkEncrypted,
                _ => return result,
            };
            let recorded = codex_utils_home_dir::find_codex_home()
                .map_err(anyhow::Error::from)
                .and_then(|home| pending(&home, item));
            if let Err(error) = recorded {
                tracing::warn!(%error, "Cannot record pending MCP Keychain access");
            }
        }
        result
    }
}

impl KeyringStore for McpKeyringStore {
    fn load(&self, service: &str, account: &str) -> Result<Option<String>, CredentialStoreError> {
        Self::observe(service, account, SilentKeyringStore.load(service, account))
    }

    fn save(&self, service: &str, account: &str, value: &str) -> Result<(), CredentialStoreError> {
        Self::observe(
            service,
            account,
            SilentKeyringStore.save(service, account, value),
        )
    }

    fn delete(&self, service: &str, account: &str) -> Result<bool, CredentialStoreError> {
        Self::observe(
            service,
            account,
            SilentKeyringStore.delete(service, account),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessChoice {
    Proceed,
    Later,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum Item {
    Direct(String),
    Encrypted,
    ForkDirect(String),
    ForkEncrypted,
}

impl Item {
    fn needs_permission(&self, home: &Path, interactive: bool) -> Result<bool> {
        let store: &dyn KeyringStore = if interactive {
            &DefaultKeyringStore
        } else {
            &SilentKeyringStore
        };
        let result = match self {
            Self::Direct(key) => store.load(KEYRING_SERVICE, key),
            Self::ForkDirect(key) => store.load(FORK_KEYRING_SERVICE, key),
            Self::Encrypted => store.load(
                "codex",
                &compute_keyring_account(home, LocalSecretsNamespace::McpOAuth),
            ),
            Self::ForkEncrypted => store.load(
                "agoodkind-codex",
                &compute_keyring_account(home, LocalSecretsNamespace::ForkMcpOAuth),
            ),
        };
        match result {
            Ok(_) => Ok(false),
            Err(err) if is_interaction_required(&err) => Ok(true),
            Err(err) => Err(err).context("Cannot check MCP Keychain access"),
        }
    }
}

#[derive(Default, PartialEq, Eq, Clone, Serialize, Deserialize)]
struct State {
    suppress: bool,
    pending: BTreeSet<Item>,
    // A one-time grant does not authorize the daemon. Only a manual retry may ask again.
    attempted: BTreeSet<Item>,
    signed_out: BTreeSet<String>,
    encrypted_requests: BTreeSet<String>,
}

fn read(home: &Path) -> Result<State> {
    let path = home.join(STATE);
    match File::open(&path) {
        Ok(file) => serde_json::from_reader(file).with_context(|| {
            format!(
                "Cannot parse MCP Keychain preferences at {}",
                path.display()
            )
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(State::default()),
        Err(error) => Err(error).with_context(|| format!("Cannot read {}", path.display())),
    }
}

fn lock_file(home: &Path, name: &str) -> Result<File> {
    std::fs::create_dir_all(home)?;
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(home.join(name))?)
}

fn update(home: &Path, change: impl FnOnce(&mut State)) -> Result<()> {
    let lock = lock_file(home, "agoodkind-mcp-keychain.lock")?;
    lock.lock()?;
    let previous = read(home)?;
    let mut state = previous.clone();
    change(&mut state);
    if state != previous {
        let mut file = NamedTempFile::new_in(home)?;
        serde_json::to_writer(&mut file, &state)?;
        file.persist(home.join(STATE))?;
    }
    Ok(())
}

fn pending(home: &Path, item: Item) -> Result<()> {
    update(home, |state| {
        if let Item::Direct(key) = &item
            && state.signed_out.contains(key)
        {
            return;
        }
        state.pending.insert(item);
    })
}

pub(crate) fn pending_encrypted(home: &Path, key: String) -> Result<()> {
    update(home, |state| {
        if !state.signed_out.contains(&key) {
            state.encrypted_requests.insert(key);
            state.pending.insert(Item::Encrypted);
        }
    })
}

pub(crate) fn sharing_allowed(home: &Path, key: &str) -> Result<bool> {
    Ok(!read(home)?.signed_out.contains(key))
}

fn clear_requests(state: &mut State, key: &str) {
    if state.encrypted_requests.remove(key) && state.encrypted_requests.is_empty() {
        state.pending.remove(&Item::Encrypted);
        state.attempted.remove(&Item::Encrypted);
    }
    for item in [
        Item::Direct(key.to_owned()),
        Item::ForkDirect(key.to_owned()),
    ] {
        state.pending.remove(&item);
        state.attempted.remove(&item);
    }
}

// [ag] Both logout and independent login retire existing shared clients.
pub(crate) fn stop_sharing(home: &Path, key: &str) -> Result<()> {
    update(home, |state| {
        state.signed_out.insert(key.to_owned());
        clear_requests(state, key);
    })
}

/// Return a status message only when the user made a choice or another terminal owns the dialog.
pub fn request_access(
    home: &Path,
    manual: bool,
    choose: impl FnOnce() -> io::Result<AccessChoice>,
) -> Result<Option<String>> {
    request_with(home, manual, choose, |item, interactive| {
        item.needs_permission(home, interactive)
    })
}

fn request_with(
    home: &Path,
    manual: bool,
    choose: impl FnOnce() -> io::Result<AccessChoice>,
    mut needs_permission: impl FnMut(&Item, bool) -> Result<bool>,
) -> Result<Option<String>> {
    // Use a separate lock so recording a new request never waits for a human decision.
    if !manual && !home.join(STATE).try_exists()? {
        return Ok(None);
    }
    let prompt = lock_file(home, "agoodkind-mcp-keychain-prompt.lock")?;
    match prompt.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Ok(manual.then(|| "Another terminal is asking for Keychain access.".into()));
        }
        Err(TryLockError::Error(error)) => return Err(error.into()),
    }
    let state = read(home)?;
    if !manual && state.suppress {
        return Ok(None);
    }

    let mut requests = Vec::new();
    for item in state.pending {
        if !manual && state.attempted.contains(&item) {
            continue;
        }
        if manual || needs_permission(&item, false)? {
            requests.push(item);
        } else {
            update(home, |state| {
                if item == Item::Encrypted {
                    state.encrypted_requests.clear();
                }
                state.pending.remove(&item);
                state.attempted.remove(&item);
            })?;
        }
    }
    if requests.is_empty() && !manual {
        return Ok(None);
    }

    match choose()? {
        AccessChoice::Never => {
            update(home, |state| state.suppress = true)?;
            return Ok(Some("Startup will skip MCP Keychain questions.".into()));
        }
        AccessChoice::Later => {
            update(home, |state| {
                state.suppress = false;
                if manual {
                    state.attempted.clear();
                }
            })?;
            return Ok(Some(
                "Startup will ask when MCP logins need permission.".into(),
            ));
        }
        AccessChoice::Proceed => {}
    }

    let mut temporary = false;
    for item in requests {
        // Logout in another process may have removed this request during the question.
        if !read(home)?.pending.contains(&item) {
            continue;
        }
        let prompt_needed = needs_permission(&item, false)?;
        if prompt_needed && needs_permission(&item, true)? {
            update(home, |state| state.suppress = true)?;
            return Ok(Some(
                "Keychain access declined. Retry in Keychain access settings.".into(),
            ));
        }
        let still_blocked = prompt_needed && needs_permission(&item, false)?;
        temporary |= still_blocked;
        update(home, |state| {
            if still_blocked && state.pending.contains(&item) {
                state.attempted.insert(item);
            } else {
                if item == Item::Encrypted {
                    state.encrypted_requests.clear();
                }
                state.pending.remove(&item);
                state.attempted.remove(&item);
            }
        })?;
    }
    if manual {
        update(home, |current| {
            current.suppress = false;
            current
                .signed_out
                .retain(|key| !state.signed_out.contains(key));
        })?;
    }
    if temporary {
        return Ok(Some("Some MCP logins still need permission for background use. Retry in Keychain access settings.".into()));
    }
    Ok(Some("Finished checking MCP Keychain access.".into()))
}

#[cfg(test)]
mod tests;
