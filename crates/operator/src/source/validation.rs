use crate::api::Validation;
use anyhow::{Context, Result, ensure};
use globset::{GlobBuilder, GlobMatcher};
use std::path::Path;
use walkdir::WalkDir;

fn pattern(value: &str, case_insensitive: bool) -> Result<GlobMatcher> {
    ensure!(
        !value.contains('\0') && !value.split('/').any(|part| matches!(part, "" | ".." | ".")),
        "validation paths must be relative"
    );
    Ok(GlobBuilder::new(value)
        .literal_separator(true)
        .case_insensitive(case_insensitive)
        .build()?
        .compile_matcher())
}

pub struct Compiled<'a> {
    files: Vec<GlobMatcher>,
    dirs: Vec<GlobMatcher>,
    any: Vec<GlobMatcher>,
    collections: Vec<(GlobMatcher, &'a [String], bool)>,
}

pub fn compile(rules: &Validation) -> Result<Compiled<'_>> {
    let patterns = |values: &[String], insensitive| {
        values
            .iter()
            .map(|value| {
                pattern(value, insensitive)
                    .with_context(|| format!("invalid validation pattern {value:?}"))
            })
            .collect::<Result<Vec<_>>>()
    };
    let mut collections = Vec::new();
    for rule in &rules.collections {
        for dir in &rule.sibling_directories {
            ensure!(
                !dir.contains(['/', '\0']) && !matches!(dir.as_str(), "." | ".." | ""),
                "invalid sibling directory {dir:?}"
            );
        }
        let matcher = pattern(&rule.file, false)
            .with_context(|| format!("invalid collection pattern {:?}", rule.file))?;
        collections.push((matcher, rule.sibling_directories.as_slice(), false));
    }
    Ok(Compiled {
        files: patterns(&rules.non_empty_files, false)?,
        dirs: patterns(&rules.directories, false)?,
        any: patterns(&rules.any_files, true)?,
        collections,
    })
}

pub fn validate(root: &Path, rules: &Validation) -> Result<u64> {
    let Compiled {
        mut files,
        mut dirs,
        any,
        mut collections,
    } = compile(rules)?;
    let mut found = any.is_empty();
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
