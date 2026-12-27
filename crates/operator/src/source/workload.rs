use crate::api::{Kind, Source, WorkloadRef};
use anyhow::{Context, Result, ensure};
use k8s_openapi::{
    api::{
        apps::v1::{Deployment, StatefulSet},
        core::v1::PodTemplateSpec,
    },
    apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta},
};
use kube::{
    Api, Client, ResourceExt,
    api::{Patch, PatchParams},
};
use serde_json::Value;

pub struct Workload {
    pub metadata: ObjectMeta,
    pub replicas: i32,
    pub ready: bool,
    pub selector: LabelSelector,
    template: PodTemplateSpec,
    kind: Kind,
    deletes_claims: bool,
    claims: Vec<(String, String)>,
}

impl From<Deployment> for Workload {
    fn from(d: Deployment) -> Self {
        let ready = d.status.as_ref().is_some_and(|s| {
            s.observed_generation >= d.metadata.generation
                && s.ready_replicas == Some(1)
                && s.updated_replicas == Some(1)
                && s.available_replicas == Some(1)
        });
        Self {
            metadata: d.metadata,
            replicas: d.spec.replicas.unwrap_or(1),
            ready,
            selector: d.spec.selector,
            template: d.spec.template,
            kind: Kind::Deployment,
            deletes_claims: false,
            claims: vec![],
        }
    }
}

impl From<StatefulSet> for Workload {
    fn from(d: StatefulSet) -> Self {
        let ready = d.status.as_ref().is_some_and(|s| {
            s.observed_generation >= d.metadata.generation
                && s.replicas == 1
                && s.ready_replicas == Some(1)
                && s.available_replicas == Some(1)
                && s.current_revision == s.update_revision
        });
        let spec = d.spec;
        let ordinal = spec
            .ordinals
            .as_ref()
            .and_then(|o| o.start)
            .unwrap_or_default();
        let claims = spec
            .volume_claim_templates
            .iter()
            .flatten()
            .map(|v| {
                let name = v.name_any();
                let claim = format!(
                    "{name}-{}-{ordinal}",
                    d.metadata.name.as_deref().unwrap_or_default()
                );
                (name, claim)
            })
            .collect();
        Self {
            metadata: d.metadata,
            replicas: spec.replicas.unwrap_or(1),
            ready,
            selector: spec.selector,
            template: spec.template,
            kind: Kind::StatefulSet,
            claims,
            deletes_claims: spec
                .persistent_volume_claim_retention_policy
                .is_some_and(|p| p.when_scaled.as_deref() == Some("Delete")),
        }
    }
}

impl Workload {
    pub async fn load(client: &Client, ns: &str, kind: Kind, name: &str) -> Result<Option<Self>> {
        Ok(match kind {
            Kind::Deployment => Api::<Deployment>::namespaced(client.clone(), ns)
                .get_opt(name)
                .await?
                .map(Self::from),
            Kind::StatefulSet => Api::<StatefulSet>::namespaced(client.clone(), ns)
                .get_opt(name)
                .await?
                .map(Self::from),
        })
    }
    pub fn identity(&self) -> Result<WorkloadRef> {
        Ok(WorkloadRef {
            kind: self.kind,
            name: self
                .metadata
                .name
                .clone()
                .context("missing workload name")?,
            uid: self.metadata.uid.clone().context("missing workload UID")?,
        })
    }
    pub fn validate(&self, source: &Source) -> Result<()> {
        ensure!(
            !self.deletes_claims,
            "StatefulSet whenScaled: Delete may delete PVCs"
        );
        ensure!(
            self.replicas == 1 && self.metadata.deletion_timestamp.is_none(),
            "expected a single replica workload"
        );
        ensure!(
            self.selector
                .match_expressions
                .as_ref()
                .is_none_or(Vec::is_empty)
                && self
                    .selector
                    .match_labels
                    .as_ref()
                    .is_some_and(|l| !l.is_empty()),
            "expected matchLabels selector"
        );
        let pod = self
            .template
            .spec
            .as_ref()
            .context("missing pod template")?;
        if let Source::HostPath { node_name, .. } = source
            && let Some(node) = pod.node_name.as_deref().filter(|n| !n.is_empty())
        {
            ensure!(
                node == node_name,
                "workload nodeName {node} conflicts with source nodeName {node_name}"
            );
        }
        let mounted=pod.containers.iter().chain(pod.init_containers.iter().flatten())
          .flat_map(|c|c.volume_mounts.iter().flatten()).any(|m|{
            if let Some((_,claim))=self.claims.iter().find(|(name,_)|name==&m.name){
                return matches!(source,Source::PersistentVolumeClaim{claim_name} if claim_name==claim);
            }
            pod.volumes.iter().flatten().any(|v|v.name==m.name && super::matches(source, v))
          });
        ensure!(mounted, "workload does not mount the selected volume");
        Ok(())
    }
    pub async fn patch(&self, client: &Client, ns: &str, patch: Value) -> Result<()> {
        let target = self.identity()?;
        let params = PatchParams::default();
        let body = Patch::Merge(patch);
        match target.kind {
            Kind::Deployment => {
                Api::<Deployment>::namespaced(client.clone(), ns)
                    .patch(&target.name, &params, &body)
                    .await?;
            }
            Kind::StatefulSet => {
                Api::<StatefulSet>::namespaced(client.clone(), ns)
                    .patch(&target.name, &params, &body)
                    .await?;
            }
        }
        Ok(())
    }
}
