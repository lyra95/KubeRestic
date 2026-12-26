use super::{
    ContextData,
    recovery::{Recovery, owns_stop},
};
use crate::{
    api::{BackupPlan, Phase},
    source::Workload,
};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::authorization::v1::{ResourceAttributes, SelfSubjectAccessReview};
use kube::api::PostParams;
use kube::{Api, ResourceExt, api::ListParams};

impl ContextData {
    pub(super) async fn initialize(
        &self,
        manager: &crate::tls::Manager,
    ) -> Result<crate::tls::Active> {
        // Listing and watching plans are the only operations required across all namespaces.
        Api::<BackupPlan>::all(self.client.clone())
            .list_metadata(&ListParams::default().limit(1))
            .await
            .context("cannot list BackupPlans, check the CRD and controller RBAC")?;
        let mut review = SelfSubjectAccessReview::default();
        review.spec.resource_attributes = Some(ResourceAttributes {
            group: Some("kuberestic.io".into()),
            resource: Some("backupplans".into()),
            verb: Some("watch".into()),
            ..ResourceAttributes::default()
        });
        let reviews = Api::<SelfSubjectAccessReview>::all(self.client.clone());
        let response = reviews
            .create(&PostParams::default(), &review)
            .await
            .context("cannot verify BackupPlan watch permission")?;
        ensure!(
            response.status.is_some_and(|s| s.allowed),
            "controller cannot watch BackupPlans across namespaces"
        );
        if !self.settings.managed_namespaces.is_empty() {
            crate::access::check_role(&self.client).await?;
            for ns in &self.settings.managed_namespaces {
                for (group, resource) in [
                    ("", "serviceaccounts"),
                    ("rbac.authorization.k8s.io", "rolebindings"),
                ] {
                    for verb in ["get", "create"] {
                        review.spec.resource_attributes = Some(ResourceAttributes {
                            namespace: Some(ns.clone()),
                            group: Some(group.into()),
                            resource: Some(resource.into()),
                            verb: Some(verb.into()),
                            ..ResourceAttributes::default()
                        });
                        let result = reviews.create(&PostParams::default(), &review).await?;
                        ensure!(
                            result.status.is_some_and(|s| s.allowed),
                            "controller cannot {verb} {resource} in {ns}"
                        );
                    }
                }
            }
        }
        manager
            .initialize()
            .await
            .context("webhook TLS initialization failed")
    }

    /// Best-effort recovery before exiting on a startup error. Never grant new work.
    ///
    /// # Errors
    /// Returns an error if the controller cannot list plans.
    pub async fn recover_stops(&self) -> Result<()> {
        let plans = Api::<BackupPlan>::all(self.client.clone())
            .list(&ListParams::default())
            .await?;
        for plan in plans {
            if let Err(e) = self.recover_stop(&plan).await {
                eprintln!("startup recovery failed for {}: {e:#}", plan.name_any());
            }
        }
        Ok(())
    }

    async fn recover_stop(&self, plan: &BackupPlan) -> Result<()> {
        let Some(mut status) = plan.status.clone() else {
            return Ok(());
        };
        let Some(run) = status.active.as_mut() else {
            return Ok(());
        };
        let Some(target) = &run.workload else {
            return Ok(());
        };
        if run.deadline.is_none() || (status.phase == Phase::Running && run.staged) {
            return Ok(());
        }
        let ns = plan.namespace().context("missing namespace")?;
        let Some(work) = Workload::load(&self.client, &ns, target.kind, &target.name).await? else {
            return Ok(());
        };
        if !owns_stop(&work, run) || work.identity()? != *target {
            return Ok(());
        }
        // Revoke the worker grant with optimistic concurrency before restoring replicas.
        run.aborted = true;
        status.phase = Phase::Restoring;
        status.message = "controller startup failed during downtime".into();
        self.save(plan, &status).await?;
        Recovery {
            client: &self.client,
            namespace: &ns,
            work: &work,
        }
        .restore(status.active.as_ref().context("missing active run")?)
        .await
    }
}
