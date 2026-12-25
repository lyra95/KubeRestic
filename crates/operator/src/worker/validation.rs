use crate::api::Validation;
use anyhow::{Context, Result, ensure};
use globset::{GlobBuilder, GlobMatcher};
use std::path::Path;
use walkdir::WalkDir;

fn pattern(value: &str, case_insensitive: bool) -> Result<GlobMatcher> {
    ensure!(
        !value.starts_with('/') && !value.split('/').any(|part| matches!(part, "" | ".." | ".")),
        "validation paths must be relative"
    );
    Ok(GlobBuilder::new(value)
        .literal_separator(true)
        .case_insensitive(case_insensitive)
        .build()?
        .compile_matcher())
}

pub fn validate(root: &Path, rules: &Validation) -> Result<u64> {
    let mut files = rules
        .non_empty_files
        .iter()
        .map(|s| pattern(s, false))
        .collect::<Result<Vec<_>>>()?;
    let mut dirs = rules
        .directories
        .iter()
        .map(|s| pattern(s, false))
        .collect::<Result<Vec<_>>>()?;
    let any = rules
        .any_files
        .iter()
        .map(|s| pattern(s, true))
        .collect::<Result<Vec<_>>>()?;
    let mut found = any.is_empty();
    let mut collections = rules
        .collections
        .iter()
        .map(|r| Ok((pattern(&r.file, false)?, &r.sibling_directories, false)))
        .collect::<Result<Vec<_>>>()?;
    let mut size = 0u64;
    let mut present = false;
    for entry in WalkDir::new(root).min_depth(1).follow_links(false) {
        let entry = entry?;
        present = true;
        let path = entry.path().strip_prefix(root)?;
        if entry.file_type().is_dir() {
            dirs.retain(|p| !p.is_match(path));
        } else if entry.file_type().is_file() {
            let len = entry.metadata()?.len();
            size = size.checked_add(len).context("source size overflow")?;
            if len > 0 {
                files.retain(|p| !p.is_match(path));
                found |= any.iter().any(|p| p.is_match(path));
            }
            for (matcher, siblings, matched) in &mut collections {
                if !matcher.is_match(path) {
                    continue;
                }
                *matched = true;
                ensure!(len > 0, "empty collection");
                for dir in *siblings {
                    ensure!(
                        !dir.contains('/') && !matches!(dir.as_str(), "." | ".." | ""),
                        "invalid sibling name"
                    );
                    let target = entry.path().with_file_name(dir);
                    ensure!(
                        target.symlink_metadata().is_ok_and(|m| m.is_dir()),
                        "missing sibling directory {dir}"
                    );
                }
            }
        }
    }
    ensure!(present, "empty source");
    ensure!(files.is_empty(), "required non-empty file missing");
    ensure!(dirs.is_empty(), "required directory missing");
    ensure!(found, "no matching content");
    ensure!(
        collections.iter().all(|(_, _, matched)| *matched),
        "no matching collection"
    );
    Ok(size)
}
