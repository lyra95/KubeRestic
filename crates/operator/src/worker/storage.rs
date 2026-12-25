use crate::api::{BackupPlanSpec, RepositoryBackend};
use anyhow::{Context, Result};
use std::{io::Write, path::Path};

pub(super) fn check_mounts(spec: &BackupPlanSpec) -> Result<()> {
    if !matches!(spec.repository.backend, RepositoryBackend::Rclone { .. }) {
        probe(Path::new("/repository")).context("repository mount is not writable")?;
    }
    if spec.strategy.staging.is_some() {
        probe(Path::new("/snapshots")).context("staging mount is not writable")?;
    }
    Ok(())
}

// Use an exclusive, random name. Never truncate or remove an existing repository file.
fn probe(root: &Path) -> Result<()> {
    let mut file = tempfile::Builder::new()
        .prefix(".kuberestic-")
        .tempfile_in(root)?;
    file.write_all(b"1")?;
    file.close()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn probe_preserves_contents_and_rejects_missing_mounts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("config"), "original").unwrap();
        probe(root).unwrap();
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(root.join("config")).unwrap(), "original");
        assert!(probe(&root.join("absent")).is_err());
    }
}
