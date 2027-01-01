use codex_thread_store::RolloutMigrationMode;
use codex_thread_store::RolloutMigrationProgress;
use codex_thread_store::RolloutMigrationReport;
use codex_thread_store::RolloutMigrationStatus;
use std::io;
use std::io::IsTerminal;
use std::io::Write;
use std::time::Duration;
use std::time::Instant;

const TTY_PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
const NON_TTY_PROGRESS_INTERVAL: usize = 1_000;
const MAX_EXCEPTION_DETAILS: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProgressOutput {
    Quiet,
    Tty,
    Plain,
}

pub(super) struct MigrationProgress {
    mode: RolloutMigrationMode,
    output: ProgressOutput,
    started_at: Instant,
    last_rendered_at: Instant,
    last_plain_processed: usize,
    counts: MigrationCounts,
    wrote_tty_line: bool,
}

impl MigrationProgress {
    pub(super) fn new(mode: RolloutMigrationMode, json: bool) -> Self {
        let now = Instant::now();
        let output = if json {
            ProgressOutput::Quiet
        } else if io::stderr().is_terminal()
            && std::env::var("TERM").ok().as_deref() != Some("dumb")
        {
            ProgressOutput::Tty
        } else {
            ProgressOutput::Plain
        };
        Self {
            mode,
            output,
            started_at: now,
            last_rendered_at: now,
            last_plain_processed: 0,
            counts: MigrationCounts::default(),
            wrote_tty_line: false,
        }
    }

    pub(super) fn begin(&self) {
        if self.output != ProgressOutput::Quiet {
            eprintln!("Scanning local rollouts...");
        }
    }

    pub(super) fn update(&mut self, update: RolloutMigrationProgress) {
        if let Some(status) = update.outcome_status {
            self.counts.observe(status);
        }
        match self.output {
            ProgressOutput::Quiet => {}
            ProgressOutput::Tty
                if update.processed_paths == update.total_paths
                    || self.last_rendered_at.elapsed() >= TTY_PROGRESS_INTERVAL =>
            {
                let line = self.line(update);
                let mut stderr = io::stderr().lock();
                let _ = write!(stderr, "\r\x1b[2K{line}");
                let _ = stderr.flush();
                self.last_rendered_at = Instant::now();
                self.wrote_tty_line = true;
            }
            ProgressOutput::Plain
                if update.processed_paths == update.total_paths
                    || update
                        .processed_paths
                        .saturating_sub(self.last_plain_processed)
                        >= NON_TTY_PROGRESS_INTERVAL =>
            {
                eprintln!("{}", self.line(update));
                self.last_plain_processed = update.processed_paths;
            }
            ProgressOutput::Tty | ProgressOutput::Plain => {}
        }
    }

    pub(super) fn finish(&mut self) {
        if self.output != ProgressOutput::Tty || !self.wrote_tty_line {
            return;
        }
        let mut stderr = io::stderr().lock();
        let _ = write!(stderr, "\r\x1b[2K");
        let _ = stderr.flush();
        self.wrote_tty_line = false;
    }

    pub(super) fn elapsed(&self) -> Duration {
        self.started_at.elapsed()
    }

    fn line(&self, update: RolloutMigrationProgress) -> String {
        let percent = update
            .processed_paths
            .saturating_mul(100)
            .checked_div(update.total_paths)
            .unwrap_or(100);
        let action = match self.mode {
            RolloutMigrationMode::DryRun => "Checking",
            RolloutMigrationMode::Apply => "Migrating",
        };
        let status_counts = match self.mode {
            RolloutMigrationMode::DryRun => format!(
                "{} eligible  •  {} already paginated",
                self.counts.eligible, self.counts.already_paginated
            ),
            RolloutMigrationMode::Apply => format!(
                "{} migrated  •  {} already paginated",
                self.counts.migrated, self.counts.already_paginated
            ),
        };
        format!(
            "{action} rollouts  {}/{} ({percent}%)  •  {status_counts}  •  {} skipped  •  {} failed  •  {}",
            update.processed_paths,
            update.total_paths,
            self.counts.skipped(),
            self.counts.failed,
            format_elapsed(self.elapsed()),
        )
    }
}

#[derive(Default)]
struct MigrationCounts {
    eligible: usize,
    migrated: usize,
    already_paginated: usize,
    skipped_empty: usize,
    skipped_busy: usize,
    failed: usize,
}

impl MigrationCounts {
    fn observe(&mut self, status: RolloutMigrationStatus) {
        match status {
            RolloutMigrationStatus::Eligible => self.eligible += 1,
            RolloutMigrationStatus::Migrated => self.migrated += 1,
            RolloutMigrationStatus::AlreadyPaginated => self.already_paginated += 1,
            RolloutMigrationStatus::SkippedEmpty => self.skipped_empty += 1,
            RolloutMigrationStatus::SkippedBusy => self.skipped_busy += 1,
            RolloutMigrationStatus::Failed => self.failed += 1,
        }
    }

    fn skipped(&self) -> usize {
        self.skipped_empty + self.skipped_busy
    }
}

pub(super) fn print_human_report(
    report: &RolloutMigrationReport,
    mode: RolloutMigrationMode,
    verbose: bool,
    elapsed: Duration,
    thread_storage: Option<(u64, u64)>,
) {
    let mut counts = MigrationCounts::default();
    for outcome in &report.outcomes {
        counts.observe(outcome.status);
    }
    let completion = match mode {
        RolloutMigrationMode::DryRun => "Scan complete",
        RolloutMigrationMode::Apply => "Migration complete",
    };
    println!("{completion} in {}.", format_elapsed(elapsed));
    match mode {
        RolloutMigrationMode::DryRun => println!(
            "Scanned {} rollout(s): {} eligible, {} already paginated, {} skipped ({} empty, {} busy), {} failed.",
            report.outcomes.len(),
            counts.eligible,
            counts.already_paginated,
            counts.skipped(),
            counts.skipped_empty,
            counts.skipped_busy,
            counts.failed,
        ),
        RolloutMigrationMode::Apply => println!(
            "Scanned {} rollout(s): {} migrated, {} already paginated, {} skipped ({} empty, {} busy), {} failed.",
            report.outcomes.len(),
            counts.migrated,
            counts.already_paginated,
            counts.skipped(),
            counts.skipped_empty,
            counts.skipped_busy,
            counts.failed,
        ),
    }
    if let Some((before, after)) = thread_storage {
        println!(
            "Disk used for thread storage: {} -> {}",
            format_bytes(before),
            format_bytes(after)
        );
    }
    if mode == RolloutMigrationMode::DryRun && counts.eligible > 0 {
        println!("Run `codex migrate-rollouts --apply` to migrate eligible sessions.");
    }

    if verbose {
        for outcome in &report.outcomes {
            print_outcome(outcome);
        }
        return;
    }

    let exceptions = report.outcomes.iter().filter(|outcome| {
        matches!(
            outcome.status,
            RolloutMigrationStatus::SkippedBusy | RolloutMigrationStatus::Failed
        )
    });
    let exception_count = exceptions.clone().count();
    if exception_count == 0 {
        return;
    }
    println!();
    for outcome in exceptions.take(MAX_EXCEPTION_DETAILS) {
        print_outcome(outcome);
    }
    if exception_count > MAX_EXCEPTION_DETAILS {
        println!(
            "... and {} more; rerun with --json for the complete report.",
            exception_count - MAX_EXCEPTION_DETAILS
        );
    }
}

fn print_outcome(outcome: &codex_thread_store::RolloutMigrationOutcome) {
    let status = match outcome.status {
        RolloutMigrationStatus::Eligible => "eligible",
        RolloutMigrationStatus::Migrated => "migrated",
        RolloutMigrationStatus::AlreadyPaginated => "already paginated",
        RolloutMigrationStatus::SkippedEmpty => "skipped empty",
        RolloutMigrationStatus::SkippedBusy => "skipped busy",
        RolloutMigrationStatus::Failed => "failed",
    };
    let thread_id = outcome
        .thread_id
        .map_or_else(|| "unknown".to_string(), |thread_id| thread_id.to_string());
    match &outcome.message {
        Some(message) => println!("{status}\t{thread_id}\t{message}"),
        None => println!("{status}\t{thread_id}"),
    }
}

fn format_elapsed(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    let minutes = seconds / 60;
    if minutes == 0 {
        return format!("{seconds}s");
    }
    let hours = minutes / 60;
    if hours == 0 {
        return format!("{minutes}m{:02}s", seconds % 60);
    }
    format!("{hours}h{:02}m{:02}s", minutes % 60, seconds % 60)
}

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    let bytes = bytes as f64;
    if bytes >= GIB {
        format!("{:.1} GB", bytes / GIB)
    } else if bytes >= MIB {
        format!("{:.1} MB", bytes / MIB)
    } else if bytes >= KIB {
        format!("{:.1} KB", bytes / KIB)
    } else {
        format!("{} B", bytes as u64)
    }
}
