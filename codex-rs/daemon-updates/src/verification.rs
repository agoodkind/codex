use anyhow::Result;
use anyhow::ensure;
use std::fs::Metadata;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;

// [ag] Reuse a digest only within one attempt. Check the file and process again
// after every acknowledgment, including when the updater still owns both locks.
#[derive(PartialEq, Eq)]
pub struct FileStamp {
    path: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    size: u64,
    #[cfg(unix)]
    modified: (i64, i64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(not(unix))]
    modified: Option<std::time::SystemTime>,
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

impl FileStamp {
    pub fn new(path: PathBuf, file: &Metadata) -> Self {
        Self {
            path,
            #[cfg(unix)]
            device: file.dev(),
            #[cfg(unix)]
            inode: file.ino(),
            size: file.len(),
            #[cfg(unix)]
            modified: (file.mtime(), file.mtime_nsec()),
            #[cfg(unix)]
            changed: (file.ctime(), file.ctime_nsec()),
            #[cfg(not(unix))]
            modified: file.modified().ok(),
            #[cfg(not(unix))]
            created: file.created().ok(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn revalidate(&self, actual: &Self) -> Result<()> {
        ensure!(self == actual, "The verified executable changed");
        Ok(())
    }
}
