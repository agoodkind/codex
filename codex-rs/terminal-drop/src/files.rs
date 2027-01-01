use anyhow::Context;
use anyhow::ensure;
use std::path::PathBuf;
use url::Url;

pub fn local_files(list: &str) -> impl Iterator<Item = anyhow::Result<PathBuf>> + '_ {
    list.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let url = Url::parse(line)?;
            ensure!(
                url.scheme() == "file" && url.host().is_none(),
                "expected a local file URL"
            );
            url.to_file_path()
                .map_err(|()| anyhow::anyhow!("expected a local file URL"))
        })
}

/// The larger of the original file and its staged copy counts against the input limit.
pub struct FileBudget {
    remaining: u64,
}

impl FileBudget {
    pub fn new(limit: u64) -> Self {
        Self { remaining: limit }
    }

    pub fn check(&self, original: u64) -> anyhow::Result<()> {
        ensure!(
            original <= self.remaining,
            "images exceed the 1 GiB input limit"
        );
        Ok(())
    }

    pub fn record(&mut self, original: u64, staged: u64) -> anyhow::Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(original.max(staged))
            .context("images exceed the 1 GiB input limit")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_local_file_lists_reject_remote_paths_and_charge_the_larger_copy() -> anyhow::Result<()> {
        let files = local_files("# ignored\r\nhttps://example.org/a\r\nfile://example.org/b")
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(Result::is_err));
        let mut budget = FileBudget::new(10);
        budget.record(2, 6)?;
        assert!(budget.check(5).is_err());
        budget.record(4, 2)?;
        assert!(budget.record(0, 1).is_err());
        Ok(())
    }
}
