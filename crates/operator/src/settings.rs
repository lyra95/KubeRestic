use crate::api::{
    BackupPlan, ConfigFile, RepositoryBackend,
    validation::{absolute, check_namespace, valid_namespace},
};
use anyhow::{Context, Result, ensure};
use kube::ResourceExt;

pub struct Settings {
    pub namespace: String,
    pub image: String,
    pub local_root: String,
    pub rclone_path: String,
}

impl Settings {
    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(valid_namespace(&self.namespace), "invalid POD_NAMESPACE");
        docker_image_reference::Reference::from_str(&self.image).context("invalid WORKER_IMAGE")?;
        ensure!(
            absolute(&self.local_root),
            "LOCAL_REPOSITORY_ROOT must be an absolute directory below / without empty, . or .. components"
        );
        ensure!(
            self.rclone_path.is_empty() || absolute(&self.rclone_path),
            "RCLONE_CONFIG_PATH must be an absolute file path"
        );
        Ok(())
    }

    pub(crate) fn check(&self, p: &BackupPlan) -> Result<()> {
        let spec = &p.spec;
        let ns = p.namespace().context("namespace missing")?;
        check_namespace(&ns, &self.namespace)?;
        spec.validate()?;
        match &spec.repository.backend {
            RepositoryBackend::Rclone {
                config: ConfigFile::HostPath(path),
                ..
            } => {
                ensure!(
                    *path == self.rclone_path,
                    "specify the approved rclone host path"
                );
            }
            RepositoryBackend::HostPath { path, .. } => {
                ensure!(
                    *path == format!("{}/{}/{}", self.local_root, ns, p.name_any()),
                    "local repository must use the configured root/<namespace>/<plan>"
                );
            }
            _ => (),
        }
        Ok(())
    }
}
