use crate::{BackupPlanSpec, ConfigFile, RepositoryBackend, SecretKey, Source, StageVolume};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::PersistentVolumeClaimSpec;

#[must_use]
pub fn valid_name(name: &str) -> bool {
    name.len() <= 253
        && name.split('.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}
#[must_use]
pub fn absolute(path: &str) -> bool {
    path.strip_prefix('/')
        .is_some_and(|s| s.split('/').all(|p| !matches!(p, "" | "." | "..")))
}
#[must_use]
pub fn separate(a: &str, b: &str) -> bool {
    let within = |x: &str, y: &str| x == y || x.strip_prefix(y).is_some_and(|s| s.starts_with('/'));
    !within(a, b) && !within(b, a)
}
fn check_hooks(spec: &BackupPlanSpec) -> Result<()> {
    if let Some(hook) = &spec.hooks.pre_backup {
        docker_image_reference::Reference::from_str(&hook.image)
            .context("invalid preBackup image")?;
        ensure!(
            hook.command
                .first()
                .is_some_and(|arg| !arg.trim().is_empty()),
            "missing preBackup command"
        );
        ensure!(
            hook.command
                .iter()
                .chain(&hook.args)
                .all(|arg| !arg.contains('\0')),
            "invalid preBackup argument"
        );
        hook.timeout()?;
    }
    Ok(())
}

fn check_volumes(spec: &BackupPlanSpec) -> Result<()> {
    if let Some(q) = &spec.strategy.quiesce {
        ensure!(valid_name(&q.scale_down.name), "invalid workload name");
    }
    let repo = &spec.repository.backend;
    match repo {
        RepositoryBackend::HostPath { path, node_name } => {
            ensure!(
                absolute(path) && valid_name(node_name),
                "invalid repository hostPath or nodeName"
            );
        }
        RepositoryBackend::PersistentVolumeClaim { claim_name, .. } => {
            ensure!(valid_name(claim_name), "invalid repository claim name");
        }
        RepositoryBackend::Rclone { .. } => {}
    }
    match &spec.source {
        Source::HostPath { path, node_name } => {
            ensure!(
                absolute(path) && valid_name(node_name),
                "expected an absolute hostPath and nodeName"
            );
            if let RepositoryBackend::HostPath {
                path: dest,
                node_name: node,
            } = repo
            {
                ensure!(
                    node == node_name,
                    "source and repository must use the same node"
                );
                ensure!(separate(path, dest), "source overlaps repository");
            }
        }
        Source::PersistentVolumeClaim { claim_name } => {
            ensure!(valid_name(claim_name), "invalid source claim name");
            if let RepositoryBackend::PersistentVolumeClaim {
                claim_name: dest, ..
            } = repo
            {
                ensure!(claim_name != dest, "source and repository must be distinct");
            }
        }
    }
    match spec
        .strategy
        .staging
        .as_ref()
        .and_then(|s| s.volume.as_ref())
    {
        Some(StageVolume::HostPath(h)) => {
            ensure!(
                absolute(&h.path)
                    && matches!(
                        h.type_.as_deref(),
                        None | Some("Directory" | "DirectoryOrCreate")
                    ),
                "expected a staging directory"
            );
            if let RepositoryBackend::HostPath { path, .. } = repo {
                ensure!(separate(&h.path, path), "staging overlaps repository");
            }
            if let Source::HostPath { path, .. } = &spec.source {
                ensure!(separate(path, &h.path), "source overlaps staging");
            }
        }
        Some(StageVolume::PersistentVolumeClaim(v)) => {
            ensure!(
                valid_name(&v.claim_name) && v.read_only != Some(true),
                "expected a writable staging claim"
            );
            ensure!(
                !matches!(&spec.source, Source::PersistentVolumeClaim{claim_name} if claim_name==&v.claim_name),
                "source and staging must be distinct"
            );
            if let RepositoryBackend::PersistentVolumeClaim { claim_name, .. } = repo {
                ensure!(
                    claim_name != &v.claim_name,
                    "staging and repository must be distinct"
                );
            }
        }
        Some(StageVolume::Ephemeral(v)) => {
            check_claim(
                &v.volume_claim_template
                    .as_ref()
                    .context("missing volumeClaimTemplate")?
                    .spec,
                true,
            )?;
        }
        _ => (),
    }
    Ok(())
}

/// # Errors
/// Reject unsupported PVC modes and read-only staging or repository claims.
pub fn check_claim(spec: &PersistentVolumeClaimSpec, writable: bool) -> Result<()> {
    ensure!(
        spec.volume_mode
            .as_deref()
            .is_none_or(|v| v == "Filesystem"),
        "only Filesystem PVCs are supported"
    );
    let modes = spec.access_modes.as_deref().unwrap_or_default();
    ensure!(
        !modes.is_empty()
            && modes.iter().all(|v| matches!(
                v.as_str(),
                "ReadWriteOnce" | "ReadOnlyMany" | "ReadWriteMany"
            )),
        "expected RWO, ROX or RWX (RWOP is unsupported)"
    );
    ensure!(
        !writable || modes.iter().any(|v| v != "ReadOnlyMany"),
        "PVC must allow writes"
    );
    Ok(())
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

#[must_use]
pub fn valid_namespace(name: &str) -> bool {
    valid_name(name) && !name.contains('.')
}

/// # Errors
/// Reject invalid namespace names and namespaces reserved for the system or controller.
pub fn check_namespace(namespace: &str, controller: &str) -> Result<()> {
    ensure!(valid_namespace(namespace), "invalid plan namespace");
    ensure!(
        namespace != controller && !namespace.starts_with("kube-"),
        "cannot back up system or operator namespace"
    );
    Ok(())
}

impl BackupPlanSpec {
    /// # Errors
    /// Reject invalid fields and conflicting volumes before consulting the cluster.
    pub fn validate(&self) -> Result<()> {
        check_hooks(self)?;
        check_volumes(self)?;
        self.strategy.downtime()?;
        self.strategy.check_staging_limit(0)?;
        let zone = jiff::tz::TimeZone::get(&self.time_zone).context("invalid time zone")?;
        ensure!(
            zone.iana_name() == Some(self.time_zone.as_str()),
            "invalid time zone"
        );
        for (_, schedule) in self.schedules() {
            ensure!(
                schedule.split_whitespace().count() == 5 && !schedule.contains('='),
                "expected five cron fields"
            );
        }
        if let Some(r) = &self.retention {
            ensure!(
                r.daily > 0 || r.monthly > 0 || r.weekly > 0,
                "retention cannot be empty"
            );
        }
        let repo = &self.repository;
        check_secret(&repo.password_secret_ref)?;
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
                match config {
                    ConfigFile::HostPath(path) => {
                        ensure!(absolute(path), "invalid rclone config hostPath");
                    }
                    ConfigFile::SecretRef(secret) => check_secret(secret)?,
                }
            }
            RepositoryBackend::PersistentVolumeClaim { sub_path, .. } => {
                ensure!(
                    sub_path.as_deref().is_none_or(safe_path),
                    "unsafe repository subPath"
                );
            }
            RepositoryBackend::HostPath { .. } => {}
        }
        ensure!(
            self.prune
                .as_ref()
                .and_then(|p| p.max_unused_percent)
                .is_none_or(|v| v <= 100),
            "prune.maxUnusedPercent exceeds 100"
        );
        ensure!(
            self.check
                .as_ref()
                .and_then(|c| c.read_data_subset_percent)
                .is_none_or(|v| v <= 100),
            "check.readDataSubsetPercent exceeds 100"
        );
        Ok(())
    }
}
