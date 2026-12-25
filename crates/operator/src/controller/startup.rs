use super::{
    ContextData,
    recovery::{owns_stop, scale_patch},
};
use crate::{
    api::{BackupPlan, Phase},
    source::Workload,
};
use anyhow::{Context, Result};
use kube::{Api, ResourceExt, api::ListParams};

impl ContextData {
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
        if !owns_stop(&work, run) {
            return Ok(());
        }
        let patch = scale_patch(&work, run, false)?;
        // Revoke the worker grant with optimistic concurrency before restoring replicas.
        run.aborted = true;
        status.phase = Phase::Restoring;
        status.message = "controller startup failed during downtime".into();
        self.save(plan, &status).await?;
        work.patch(&self.client, &ns, patch).await
    }
}
