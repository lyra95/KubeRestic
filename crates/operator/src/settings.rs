use crate::api::{BackupPlan, RepositoryBackend, SecretKey};
use anyhow::{Context, Result, bail, ensure};
use kube::ResourceExt;

pub struct Settings {
    pub managed_namespaces: std::collections::BTreeSet<String>,
    pub rollback_namespaces: std::collections::BTreeSet<String>,
    pub namespace: String,
    pub image: String,
    pub local_root: String,
    pub rclone_path: String,
}

fn safe_path(s: &str) -> bool {
    s.split('/').all(|part| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_ .".contains(&b))
    })
}

fn check_secret(secret: &SecretKey) -> Result<()> {
    let valid_name = !secret.name.is_empty()
        && secret.name.len() <= 253
        && secret.name.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        });
    ensure!(valid_name, "invalid Secret name");
    ensure!(
        !secret.key.is_empty()
            && secret.key.len() <= 253
            && secret.key != "."
            && !secret.key.starts_with("..")
            && secret
                .key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
        "invalid Secret key"
    );
    Ok(())
}

impl Settings {
    pub(crate) fn validate(&self) -> Result<()> {
        use crate::source::{absolute, valid_name};
        ensure!(
            valid_name(&self.namespace) && !self.namespace.contains('.'),
            "invalid POD_NAMESPACE"
        );
        for (key, namespaces) in [
            ("MANAGED_WORKER_NAMESPACES", &self.managed_namespaces),
            ("ROLLBACK_WORKER_NAMESPACES", &self.rollback_namespaces),
        ] {
            for ns in namespaces {
                ensure!(
                    valid_name(ns)
                        && !ns.contains('.')
                        && !ns.starts_with("kube-")
                        && ns != &self.namespace,
                    "invalid namespace in {key}: {ns}"
                );
            }
        }
        ensure!(
            self.managed_namespaces
                .is_disjoint(&self.rollback_namespaces),
            "MANAGED_WORKER_NAMESPACES overlaps ROLLBACK_WORKER_NAMESPACES"
        );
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
        ensure!(
            ns != self.namespace && !ns.starts_with("kube-"),
            "cannot back up system or operator namespace"
        );
        crate::source::check_spec(p)?;
        spec.strategy.downtime()?;
        spec.strategy.check_staging_limit(0)?;
        let zone = jiff::tz::TimeZone::get(&spec.time_zone).context("invalid time zone")?;
        ensure!(
            zone.iana_name() == Some(spec.time_zone.as_str()),
            "invalid time zone"
        );
        for (_, schedule) in spec.schedules() {
            ensure!(
                schedule.split_whitespace().count() == 5 && !schedule.contains('='),
                "expected five cron fields"
            );
        }
        if let Some(r) = &spec.retention {
            ensure!(
                r.daily > 0 || r.monthly > 0 || r.weekly > 0,
                "retention cannot be empty"
            );
        }
        let repo = &spec.repository;
        if let Some(password) = &repo.password_secret_ref {
            check_secret(password)?;
        }
        match &repo.backend {
            RepositoryBackend::Rclone {
                remote: alias,
                path,
                config,
            } => {
                ensure!(
                    !alias.is_empty()
                        && alias
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
                        && safe_path(path),
                    "unsafe remote name or path"
                );
                if let Some(config) = config {
                    match (&config.host_path, &config.secret_ref) {
                        (Some(h), None) if !h.is_empty() && *h == self.rclone_path => (),
                        (None, Some(secret)) => check_secret(secret)?,
                        _ => bail!("specify one rclone Secret or the approved host path"),
                    }
                }
            }
            RepositoryBackend::PersistentVolumeClaim { sub_path, .. } => {
                ensure!(
                    sub_path.as_deref().is_none_or(safe_path),
                    "unsafe repository subPath"
                );
            }
            RepositoryBackend::HostPath { path, .. } => {
                ensure!(
                    *path == format!("{}/{}/{}", self.local_root, ns, p.name_any()),
                    "local repository must use the configured root/<namespace>/<plan>"
                );
            }
        }
        Ok(())
    }
}
