use crate::access::SHARED_PASSWORD_SECRET;
use crate::api::{Password, Repository, RepositoryBackend};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::Secret;
use kube::{Api, Client};
use std::{env, fs, io::Write, path::Path};

pub async fn prepare(client: Client, repo: &Repository) -> Result<()> {
    let output = Path::new("/credentials");
    if matches!(repo.backend, RepositoryBackend::Rclone { .. }) {
        copy_input(
            Path::new("/config/rclone.conf"),
            &output.join("rclone.conf"),
        )?;
    }
    let password = output.join("password");
    match repo.password {
        Password::SecretRef(_) => copy_input(Path::new("/keys/password"), &password)
            .context("cannot read configured Restic password"),
        Password::Shared(_) => write_shared_password(client, &password).await,
    }
}

async fn write_shared_password(client: Client, output: &Path) -> Result<()> {
    let namespace = env::var("OPERATOR_NAMESPACE")?;
    let secrets: Api<Secret> = Api::namespaced(client, &namespace);
    let secret = secrets
        .get(SHARED_PASSWORD_SECRET)
        .await
        .context("cannot read shared repository password")?;
    let bytes = secret
        .data
        .as_ref()
        .and_then(|data| data.get("restic-password"))
        .with_context(|| format!("missing restic-password in {SHARED_PASSWORD_SECRET}"))?;
    write_input(output, &bytes.0)
}

fn copy_input(source: &Path, output: &Path) -> Result<()> {
    let bytes = fs::read(source).with_context(|| format!("cannot read {}", source.display()))?;
    write_input(output, &bytes)
}

fn write_input(output: &Path, bytes: &[u8]) -> Result<()> {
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
    options.open(output)?.write_all(bytes)?;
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
