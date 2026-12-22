use codex_protocol::launch_environment::command_cache::CommandCache;
use std::io::IsTerminal;
use std::ops::Deref;
use std::process::Stdio;

use codex_model_provider_info::AwsAuthRefreshConfig;
use tokio::process::Command;
use tokio::sync::Semaphore;

/// Shares the configured AWS reauthentication command across Bedrock providers.
#[derive(Debug)]
pub(crate) struct AwsAuthRecovery {
    config: AwsAuthRefreshConfig,
    refresh_lock: Semaphore,
    generation: CommandCache<u64>,
}

impl AwsAuthRecovery {
    pub(crate) fn new(config: AwsAuthRefreshConfig) -> Self {
        Self {
            config,
            refresh_lock: Semaphore::new(/*permits*/ 1),
            generation: CommandCache::default(),
        }
    }

    pub(crate) async fn refresh(&self) -> std::io::Result<()> {
        if self.config.command != "aws" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "AWS auth refresh command must be `aws`",
            ));
        }

        let launches = self.generation.current();
        let generation = *launches.lock().await;
        let _refresh_lock = self
            .refresh_lock
            .acquire()
            .await
            .map_err(std::io::Error::other)?;
        if *launches.lock().await != generation {
            return Ok(());
        }

        let interactive = std::io::stdin().is_terminal();
        let mut command = if interactive {
            Command::new(&self.config.command)
        } else {
            Command::from(codex_utils_process::background_command(
                &self.config.command,
            ))
        };
        codex_protocol::launch_environment::apply(command.as_std_mut());
        command
            .args(self.config.args.iter().map(Deref::deref))
            .stdin(if interactive {
                Stdio::inherit()
            } else {
                Stdio::null()
            })
            // Keep interactive prompts visible without corrupting app-server's JSON-RPC stdout.
            .stdout(std::io::stderr())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);

        let status = tokio::time::timeout(self.config.timeout(), command.status())
            .await
            .map_err(|_| {
                std::io::Error::other(format!(
                    "AWS auth refresh command timed out after {} ms",
                    self.config.timeout_ms
                ))
            })?
            .map_err(|error| {
                std::io::Error::other(format!(
                    "failed to run AWS auth refresh command `{}`: {error}",
                    self.config.command
                ))
            })?;

        if status.success() {
            *launches.lock().await = Some(generation.unwrap_or_default() + 1);
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "AWS auth refresh command exited with {status}"
            )))
        }
    }
}
