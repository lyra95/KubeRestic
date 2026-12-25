mod workload;
pub use workload::Workload;

use crate::{
    Settings,
    api::{BackupPlan, Source, StageVolume, WorkloadRef},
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

fn valid_name(name: &str) -> bool {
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
fn absolute(path: &str) -> bool {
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

pub fn check_spec(p: &BackupPlan) -> Result<()> {
    let spec = &p.spec;
    if let Some(q) = &spec.strategy.quiesce {
        ensure!(valid_name(&q.scale_down.name), "invalid workload name");
    }
    let repo = &spec.repository.uri;
    match &spec.source {
        Source::HostPath { path, node_name } => {
            ensure!(
                absolute(path) && valid_name(node_name),
                "expected an absolute hostPath and nodeName"
            );
            ensure!(separate(path, repo), "source overlaps repository");
        }
        Source::PersistentVolumeClaim { claim_name } => {
            ensure!(valid_name(claim_name), "invalid source claim name");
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
            ensure!(separate(&h.path, repo), "staging overlaps repository");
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
        "staging PVC must allow writes"
    );
    Ok(())
}

async fn claim_uid(client: &Client, ns: &str, name: &str, writable: bool) -> Result<String> {
    let pvc = Api::<PersistentVolumeClaim>::namespaced(client.clone(), ns)
        .get_opt(name)
        .await?
        .context("PVC missing")?;
    ensure!(
        pvc.metadata.deletion_timestamp.is_none(),
        "PVC is terminating"
    );
    check_claim(pvc.spec.as_ref().context("PVC has no spec")?, writable)?;
    pvc.uid().context("PVC has no UID")
}

pub async fn resolve(client: &Client, settings: &Settings, p: &BackupPlan) -> Result<Resolved> {
    settings.check(p)?;
    let ns = p.namespace().context("missing plan namespace")?;
    let spec = &p.spec;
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
            && other.spec.repository.uri == spec.repository.uri),
        "only one plan per repository URI is supported"
    );
    Ok(Resolved { uid, workload })
}
