use crate::api::{Repository, RepositoryBackend};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::Secret;
use kube::{Api, Client};
use std::{env, fs, io::Write, path::Path};

const DEFAULTS: &str = "kuberestic-credentials";

pub async fn prepare(client: Client, repo: &Repository) -> Result<()> {
    let defaults = if repo.needs_defaults() {
        let namespace = env::var("OPERATOR_NAMESPACE")?;
        let secrets: Api<Secret> = Api::namespaced(client, &namespace);
        Some(
            secrets
                .get(DEFAULTS)
                .await
                .context("cannot read shared repository credentials")?,
        )
    } else {
        None
    };
    let output = Path::new("/credentials");
    materialize(
        defaults.as_ref(),
        "restic-password",
        repo.password_secret_ref
            .as_ref()
            .map(|_| Path::new("/keys/password")),
        &output.join("password"),
    )?;
    if matches!(repo.backend, RepositoryBackend::Rclone { .. }) {
        materialize(
            defaults.as_ref(),
            "rclone.conf",
            repo.rclone_config()
                .map(|_| Path::new("/config/rclone.conf")),
            &output.join("rclone.conf"),
        )?;
    }
    Ok(())
}

// Resolve each input independently and freeze it for the lifetime of this Pod.
fn materialize(
    defaults: Option<&Secret>,
    key: &str,
    local: Option<&Path>,
    output: &Path,
) -> Result<()> {
    let input;
    let bytes = if let Some(path) = local {
        input = fs::read(path).with_context(|| format!("cannot read configured {key} override"))?;
        input.as_slice()
    } else {
        &defaults
            .and_then(|s| s.data.as_ref()?.get(key))
            .with_context(|| format!("missing {key} in {DEFAULTS}"))?
            .0
    };
    ensure!(!bytes.is_empty(), "empty {key}");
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
    use k8s_openapi::ByteString;
    use tempfile::tempdir;

    #[test]
    fn missing_and_empty_overrides_never_fall_back_to_defaults() {
        let dir = tempdir().unwrap();
        let output = dir.path().join("output");
        let local = dir.path().join("override");
        let defaults = Secret {
            data: Some([("rclone.conf".into(), ByteString(b"shared".to_vec()))].into()),
            ..Secret::default()
        };
        let prepare = |path| materialize(Some(&defaults), "rclone.conf", path, &output);
        assert!(prepare(Some(&local)).is_err());
        fs::write(&local, []).unwrap();
        assert!(prepare(Some(&local)).is_err());
        assert!(!output.exists());
        fs::write(&local, "custom").unwrap();
        prepare(Some(&local)).unwrap();
        fs::write(&local, "changed").unwrap();
        assert_eq!(fs::read(&output).unwrap(), b"custom");
        fs::remove_file(&output).unwrap();
        prepare(None).unwrap();
        assert_eq!(fs::read(output).unwrap(), b"shared");
    }
}
