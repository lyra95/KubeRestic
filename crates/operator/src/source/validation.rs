use anyhow::{Context, Result, ensure};
use std::path::Path;
use walkdir::WalkDir;

pub fn source_size(root: &Path) -> Result<u64> {
    let mut entries = WalkDir::new(root).min_depth(1).into_iter().peekable();
    ensure!(entries.peek().is_some(), "empty source");
    entries.try_fold(0u64, |size, entry| {
        let entry = entry?;
        if entry.file_type().is_file() {
            return size
                .checked_add(entry.metadata()?.len())
                .context("source size overflow");
        }
        Ok(size)
    })
}
