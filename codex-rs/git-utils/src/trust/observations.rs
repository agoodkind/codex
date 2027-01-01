//! [ag] Interpret filesystem observations for Git trust resolution.

use codex_file_system::FileMetadata;

pub(super) const MAX_GIT_METADATA_FILE_BYTES: u64 = 64 * 1024;

pub(super) fn metadata_file(metadata: &FileMetadata) -> bool {
    metadata.is_file && !metadata.is_symlink && metadata.size <= MAX_GIT_METADATA_FILE_BYTES
}

pub(super) fn parse_gitdir(contents: &[u8]) -> Option<&[u8]> {
    let target = contents.trim_ascii().strip_prefix(b"gitdir:")?.trim_ascii();
    (!target.is_empty()).then_some(target)
}
