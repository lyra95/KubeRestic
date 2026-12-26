pub mod validation;
mod workload;
pub use workload::Workload;

use crate::{
    Settings,
    api::{BackupPlan, RepositoryBackend, Source, StageVolume, WorkloadRef},
};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::{PersistentVolumeClaim, PersistentVolumeClaimSpec, Volume};
use kube::{Api, Client, ResourceExt};
use serde_json::{Value, json};

pub struct Resolved {
    pub uid: String,
    pub workload: Option<Workload>,
}
impl Resolved {
    pub fn target(&self) -> Result<Option<WorkloadRef>> {
        self.workload.as_ref().map(Workload::identity).transpose()
    }
}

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
pub fn absolute(path: &str) -> bool {
    path.strip_prefix('/')
        .is_some_and(|s| s.split('/').all(|p| !matches!(p, "" | "." | "..")))
}
fn separate(a: &str, b: &str) -> bool {
    let within = |x: &str, y: &str| x == y || x.strip_prefix(y).is_some_and(|s| s.starts_with('/'));
    !within(a, b) && !within(b, a)
}
impl Source {
    pub fn matches(&self, v: &Volume) -> bool {
        match self {
            Self::HostPath { path, .. } => v.host_path.as_ref().is_some_and(|h| &h.path == path),
            Self::PersistentVolumeClaim { claim_name } => v
                .persistent_volume_claim
                .as_ref()
                .is_some_and(|p| &p.claim_name == claim_name),
        }
    }
    pub fn volume(&self) -> Value {
        match self {
            Self::HostPath { path, .. } => {
                json!({"name":"source","hostPath":{"path":path,"type":"Directory"}})
            }
            Self::PersistentVolumeClaim { claim_name } => {
                json!({"name":"source","persistentVolumeClaim":{"claimName":claim_name,"readOnly":true}})
            }
        }
    }
}

fn check_hooks(spec: &crate::api::BackupPlanSpec) -> Result<()> {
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

pub fn check_spec(p: &BackupPlan) -> Result<()> {
    let spec = &p.spec;
    check_hooks(spec)?;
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

pub fn check_claim_state(pvc: &PersistentVolumeClaim) -> Result<()> {
    ensure!(
        pvc.metadata.deletion_timestamp.is_none(),
        "PVC {} is terminating",
        pvc.name_any()
    );
    ensure!(
        pvc.status.as_ref().and_then(|s| s.phase.as_deref()) != Some("Lost"),
        "PVC {} is Lost",
        pvc.name_any()
    );
    Ok(())
}

async fn claim_uid(client: &Client, ns: &str, name: &str, writable: bool) -> Result<String> {
    let pvc = Api::<PersistentVolumeClaim>::namespaced(client.clone(), ns)
        .get_opt(name)
        .await?
        .context("PVC missing")?;
    check_claim_state(&pvc)?;
    check_claim(pvc.spec.as_ref().context("PVC has no spec")?, writable)?;
    pvc.uid().context("PVC has no UID")
}

pub async fn resolve(client: &Client, settings: &Settings, p: &BackupPlan) -> Result<Resolved> {
    settings.check(p)?;
    let ns = p.namespace().context("missing plan namespace")?;
    let spec = &p.spec;
    crate::access::check_worker(client, &ns, p, settings).await?;
    if let Some(node_name) = spec.worker_node() {
        let nodes = Api::<k8s_openapi::api::core::v1::Node>::all(client.clone());
        let node = nodes
            .get_opt(node_name)
            .await?
            .with_context(|| format!("hostPath node {node_name} does not exist"))?;
        ensure!(
            node.metadata.deletion_timestamp.is_none(),
            "hostPath node {node_name} is terminating"
        );
    }
    let uid = match &spec.source {
        Source::HostPath { .. } => "hostpath".to_owned(),
        Source::PersistentVolumeClaim { claim_name } => {
            claim_uid(client, &ns, claim_name, false).await?
        }
    };
    if let Some(StageVolume::PersistentVolumeClaim(v)) = spec
        .strategy
        .staging
        .as_ref()
        .and_then(|s| s.volume.as_ref())
    {
        claim_uid(client, &ns, &v.claim_name, true).await?;
    }
    if let RepositoryBackend::PersistentVolumeClaim { claim_name, .. } = &spec.repository.backend {
        claim_uid(client, &ns, claim_name, true).await?;
    }
    let workload = if let Some(q) = &spec.strategy.quiesce {
        let target = &q.scale_down;
        let work = Workload::load(client, &ns, target.kind, &target.name)
            .await?
            .context("workload missing")?;
        work.validate(&spec.source)?;
        Some(work)
    } else {
        None
    };
    let plans = Api::<BackupPlan>::all(client.clone())
        .list(&kube::api::ListParams::default())
        .await?;
    ensure!(
        !plans.iter().any(|other| (other.namespace() != p.namespace()
            || other.name_any() != p.name_any())
            && repositories_overlap(p, other)),
        "repositories must not overlap across plans"
    );
    Ok(Resolved { uid, workload })
}

pub fn repositories_overlap(plan: &BackupPlan, other: &BackupPlan) -> bool {
    use RepositoryBackend::{HostPath, PersistentVolumeClaim, Rclone};
    match (
        &plan.spec.repository.backend,
        &other.spec.repository.backend,
    ) {
        (
            HostPath {
                path: x,
                node_name: node,
            },
            HostPath {
                path: y,
                node_name: other_node,
            },
        ) => node == other_node && !separate(x, y),
        (
            PersistentVolumeClaim {
                claim_name: x,
                sub_path,
            },
            PersistentVolumeClaim {
                claim_name: y,
                sub_path: other_path,
            },
        ) => {
            plan.namespace() == other.namespace()
                && x == y
                && !matches!((sub_path, other_path), (Some(left), Some(right)) if separate(left, right))
        }
        (
            Rclone {
                remote: x, path, ..
            },
            Rclone {
                remote: y,
                path: other_path,
                ..
            },
        ) => x == y && !separate(path, other_path),
        _ => false,
    }
}
