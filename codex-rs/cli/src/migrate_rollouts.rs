mod progress; // [ag]
use progress::MigrationProgress;
use progress::print_human_report;

use std::io;
use std::path::Path;

use anyhow::Context;
use clap::Parser;
use codex_core::config::ConfigBuilder;
use codex_protocol::ThreadId;
use codex_thread_store::LocalThreadStore;
use codex_thread_store::LocalThreadStoreConfig;
use codex_thread_store::RolloutMigrationMode;
use codex_thread_store::RolloutMigrationOptions;
use codex_thread_store::RolloutMigrationStatus;
use codex_utils_cli::CliConfigOverrides;

#[derive(Debug, Parser)]
pub(crate) struct MigrateRolloutsCommand {
    /// Publish the migration. Without this flag the command only reports eligible sessions.
    #[arg(long)]
    apply: bool,

    /// Restrict inspection or migration to one or more thread IDs.
    #[arg(long, value_name = "THREAD_ID", value_parser = ThreadId::from_string)]
    thread: Vec<ThreadId>,

    /// Limit aggregate rollout read and write throughput, in MiB per second.
    #[arg(
        long,
        value_name = "MIB",
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    max_mib_per_second: Option<u64>,

    /// Emit the complete per-thread report as JSON.
    #[arg(long)]
    json: bool,

    /// Print one line for every inspected rollout.
    #[arg(long)]
    verbose: bool,
}

impl MigrateRolloutsCommand {
    fn options(self) -> RolloutMigrationOptions {
        let mode = if self.apply {
            RolloutMigrationMode::Apply
        } else {
            RolloutMigrationMode::DryRun
        };
        RolloutMigrationOptions {
            mode,
            thread_ids: self.thread,
            max_mib_per_second: self.max_mib_per_second,
        }
    }
}

pub(crate) async fn run(
    command: MigrateRolloutsCommand,
    config_overrides: CliConfigOverrides,
) -> anyhow::Result<()> {
    let overrides = config_overrides
        .parse_overrides()
        .map_err(anyhow::Error::msg)?;
    let config = ConfigBuilder::default()
        .cli_overrides(overrides)
        .build()
        .await?;
    let otel = codex_core::otel_init::build_provider(
        &config,
        codex_build_info::runtime_version(),
        /*service_name_override*/ None,
        /*default_analytics_enabled*/ true,
    )
    .unwrap_or_else(|error| {
        eprintln!("Could not create otel exporter: {error}");
        None
    });
    codex_core::otel_init::record_process_start(otel.as_ref(), "codex_migrate_rollouts");
    let json = command.json;
    let verbose = command.verbose;
    let options = command.options();
    let mode = options.mode;
    let thread_history_db_path = config.sqlite.thread_history_db_path();
    let thread_storage_before = if mode == RolloutMigrationMode::Apply && !json {
        thread_storage_bytes(
            config.codex_home.as_path(),
            thread_history_db_path.as_path(),
        )
        .await
        .ok()
    } else {
        None
    };
    let state_db = if mode == RolloutMigrationMode::Apply {
        Some(
            codex_rollout::state_db::try_init(&config)
                .await
                .context("failed to initialize local thread metadata")?,
        )
    } else {
        None
    };
    let store = LocalThreadStore::new(LocalThreadStoreConfig::from_config(&config), state_db);
    let mut progress = MigrationProgress::new(mode, json);
    progress.begin();
    let result = store
        .migrate_rollouts_with_progress(options, |update| progress.update(update))
        .await;
    progress.finish();
    let report = result?;
    let thread_storage = match thread_storage_before {
        Some(before) => thread_storage_bytes(
            config.codex_home.as_path(),
            thread_history_db_path.as_path(),
        )
        .await
        .ok()
        .map(|after| (before, after)),
        None => None,
    };

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print_human_report(&report, mode, verbose, progress.elapsed(), thread_storage);
    }

    if report
        .outcomes
        .iter()
        .any(|outcome| outcome.status == RolloutMigrationStatus::Failed)
    {
        anyhow::bail!("one or more rollout migrations failed");
    }
    Ok(())
}

async fn thread_storage_bytes(codex_home: &Path, thread_history_db_path: &Path) -> io::Result<u64> {
    let mut bytes = 0_u64;
    let mut directories = vec![
        codex_home.join(codex_rollout::SESSIONS_SUBDIR),
        codex_home.join(codex_rollout::ARCHIVED_SESSIONS_SUBDIR),
    ];
    while let Some(directory) = directories.pop() {
        let mut entries = match tokio::fs::read_dir(&directory).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        while let Some(entry) = entries.next_entry().await? {
            let file_type = entry.file_type().await?;
            if file_type.is_dir() {
                directories.push(entry.path());
            } else if file_type.is_file() {
                bytes = bytes.saturating_add(entry.metadata().await?.len());
            }
        }
    }

    for suffix in ["", "-wal", "-shm"] {
        let mut path = thread_history_db_path.as_os_str().to_owned();
        path.push(suffix);
        match tokio::fs::metadata(path).await {
            Ok(metadata) => bytes = bytes.saturating_add(metadata.len()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
}
