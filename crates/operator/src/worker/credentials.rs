use crate::api::{Repository, RepositoryBackend};
use anyhow::{Context, Result, ensure};
use std::{fs, io::Write, path::Path};

pub fn prepare(repo: &Repository) -> Result<()> {
    let output = Path::new("/credentials");
    if matches!(repo.backend, RepositoryBackend::Rclone { .. }) {
        copy_input(
            Path::new("/config/rclone.conf"),
            &output.join("rclone.conf"),
        )?;
    }
    copy_input(Path::new("/keys/password"), &output.join("password"))
        .context("cannot read configured Restic password")
}

fn copy_input(source: &Path, output: &Path) -> Result<()> {
    let bytes = fs::read(source).with_context(|| format!("cannot read {}", source.display()))?;
    ensure!(
        !bytes.is_empty(),
        "empty credential for {}",
        output.display()
    );
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(output)?.write_all(&bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn config_must_exist_and_be_nonempty_before_it_is_copied() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("output");
        let local = dir.path().join("override");
        let prepare = || copy_input(&local, &output);
        assert!(prepare().is_err());
        fs::write(&local, []).unwrap();
        assert!(prepare().is_err());
        assert!(!output.exists());
        fs::write(&local, "custom").unwrap();
        prepare().unwrap();
        fs::write(&local, "changed").unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"custom");
    }
}
