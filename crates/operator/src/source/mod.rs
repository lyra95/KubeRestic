pub mod validation;
mod workload;
pub use workload::Workload;

use crate::api::validation::{check_claim, separate};
use crate::{
    Settings,
    api::{BackupPlan, RepositoryBackend, Source, StageVolume, WorkloadRef},
};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Volume};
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

pub fn matches(source: &Source, v: &Volume) -> bool {
    match source {
        Source::HostPath { path, .. } => v.host_path.as_ref().is_some_and(|h| &h.path == path),
        Source::PersistentVolumeClaim { claim_name } => v
            .persistent_volume_claim
            .as_ref()
            .is_some_and(|p| &p.claim_name == claim_name),
    }
}
pub fn volume(source: &Source) -> Value {
    match source {
        Source::HostPath { path, .. } => {
            json!({"name":"source","hostPath":{"path":path,"type":"Directory"}})
        }
        Source::PersistentVolumeClaim { claim_name } => {
            json!({"name":"source","persistentVolumeClaim":{"claimName":claim_name,"readOnly":true}})
        }
    }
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
