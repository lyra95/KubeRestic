use crate::{
    api::{BackupPlan, Phase, Run},
    source::{Resolved, Workload},
};
use anyhow::{Context, Result, ensure};
use k8s_openapi::api::core::v1::Pod;
use kube::{Api, Client, ResourceExt, api::ListParams};
use serde_json::{Value, json};
pub const MARKER: &str = "kuberestic.io/stopped-by";

fn owner(d: &Workload) -> Option<&String> {
    d.metadata.annotations.as_ref()?.get(MARKER)
}

pub fn scale_patch(d: &Workload, run: &Run, stop: bool) -> Result<Value> {
    ensure!(
        run.workload.as_ref() == Some(&d.identity()?),
        "workload replaced"
    );
    let (marker, count) = if stop {
        ensure!(
            owner(d).is_none() && d.replicas == 1 && d.ready,
            "workload is not ready to stop"
        );
        (Some(run.pod_uid.as_str()), 0)
    } else {
        ensure!(owner(d) == Some(&run.pod_uid), "run does not own this stop");
        (None, if d.replicas == 0 { 1 } else { d.replicas })
    };
    Ok(
        json!({"metadata":{"resourceVersion":d.metadata.resource_version.as_ref().context("missing resourceVersion")?,"annotations":{(MARKER):marker}},"spec":{"replicas":count}}),
    )
}

pub fn init_done(p: &Pod, name: &str) -> bool {
    p.status
        .as_ref()
        .and_then(|s| s.init_container_statuses.as_ref())
        .into_iter()
        .flatten()
        .any(|c| {
            c.name == name
                && c.state
                    .as_ref()
                    .and_then(|s| s.terminated.as_ref())
                    .is_some_and(|t| t.exit_code == 0)
        })
}

pub fn finished(p: &Pod) -> bool {
    p.metadata.deletion_timestamp.is_some()
        || matches!(
            p.status.as_ref().and_then(|s| s.phase.as_deref()),
            Some("Failed" | "Succeeded")
        )
}

pub fn failed_step(p: &Pod) -> bool {
    p.status
        .iter()
        .flat_map(|s| {
            s.init_container_statuses
                .iter()
                .chain(s.container_statuses.iter())
        })
        .flatten()
        .any(|c| {
            c.state
                .as_ref()
                .and_then(|s| s.terminated.as_ref())
                .is_some_and(|t| t.exit_code != 0)
        })
}

pub fn should_abort(run: &Run, pod: Option<&Pod>, cancel: bool, now: i64) -> bool {
    cancel
        || run.aborted
        || pod.is_none_or(|p| finished(p) || failed_step(p))
        || run.deadline.is_some_and(|d| now >= d)
}

pub fn owns_stop(work: &Workload, run: &Run) -> bool {
    owner(work) == Some(&run.pod_uid)
}

// A quiesced backup must wait for the last workload pod to exit.
pub const fn backup_phase(run: &Run, waiting_for_stop: bool) -> Phase {
    if waiting_for_stop {
        Phase::Stopping
    } else if run.staged {
        Phase::Copying
    } else {
        Phase::Running
    }
}

fn restored_phase(work: &Workload, run: &Run, cancel: bool) -> Phase {
    if owner(work).is_some() || work.replicas != 1 {
        return Phase::Failed;
    }
    if !work.ready {
        return Phase::Restoring;
    }
    if run.aborted || cancel {
        Phase::Failed
    } else {
        run.result.unwrap_or(Phase::Running)
    }
}

pub struct Recovery<'a> {
    pub client: &'a Client,
    pub namespace: &'a str,
    pub work: &'a Workload,
}
impl Recovery<'_> {
    async fn scale(&self, run: &Run, stop: bool) -> Result<()> {
        self.work
            .patch(
                self.client,
                self.namespace,
                scale_patch(self.work, run, stop)?,
            )
            .await
    }
    pub(super) async fn restore(&self, run: &Run) -> Result<()> {
        // Scaling back up can create a replacement while the old Pod is terminating.
        if self.work.replicas == 0 && !self.stopped().await? {
            return Ok(());
        }
        self.scale(run, false).await
    }

    async fn stopped(&self) -> Result<bool> {
        let selector = &self.work.selector;
        ensure!(
            selector
                .match_expressions
                .as_ref()
                .is_none_or(Vec::is_empty),
            "only matchLabels selectors supported"
        );
        let labels = selector
            .match_labels
            .as_ref()
            .context("missing matchLabels")?;
        ensure!(!labels.is_empty(), "empty selector");
        let query = labels
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(",");
        let pods: Api<Pod> = Api::namespaced(self.client.clone(), self.namespace);
        Ok(pods
            .list(&ListParams::default().labels(&query))
            .await?
            .items
            .is_empty())
    }

    // Never acquire a stop during recovery. The caller validates the current
    // workload before the first conditional patch only.
    pub async fn advance(
        &self,
        run: &mut Run,
        phase: Phase,
        pod: Option<&Pod>,
        cancel: bool,
        now: i64,
    ) -> Result<Phase> {
        let d = self.work;
        if run.workload.as_ref() != Some(&d.identity()?) {
            return Ok(Phase::Failed);
        }
        let ours = owns_stop(d, run);
        let direct = phase == Phase::Running;
        if direct && !cancel && pod.is_some_and(finished) {
            run.result = Some(super::worker_phase(pod, run.operation));
        }
        if phase != Phase::Restoring
            && run.result.is_none()
            && (should_abort(run, pod, cancel, now) || d.metadata.deletion_timestamp.is_some())
        {
            run.aborted = true;
        }
        if !run.aborted && phase == Phase::Stopping && !ours {
            self.scale(run, true).await?;
            return Ok(Phase::Stopping);
        }
        if !run.aborted && phase != Phase::Restoring {
            if !ours || d.replicas != 0 {
                run.aborted = true;
            } else if phase == Phase::Stopping {
                let pods_gone = self.stopped().await?;
                return Ok(backup_phase(run, !pods_gone));
            } else if phase == Phase::Copying && !pod.is_some_and(|p| init_done(p, "copy")) {
                return Ok(Phase::Copying);
            } else if direct && run.result.is_none() {
                return Ok(Phase::Running);
            }
        }
        if ours {
            self.restore(run).await?;
            return Ok(Phase::Restoring);
        }
        if phase != Phase::Restoring {
            return Ok(Phase::Failed);
        }
        Ok(restored_phase(d, run, cancel))
    }
}

pub fn matches_source(pod: &Pod, p: &BackupPlan, source: &Resolved) -> bool {
    pod.labels().get(super::jobs::SOURCE_UID) == Some(&source.uid)
        && pod
            .spec
            .as_ref()
            .and_then(|s| s.volumes.as_ref())
            .into_iter()
            .flatten()
            .any(|v| v.name == "source" && crate::source::matches(&p.spec.source, v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::run;
    use test_support::fixtures::wordpress_deployment;

    #[test]
    fn stop_precedes_both_copy_and_direct_backup() {
        let mut run = run();
        assert_eq!(backup_phase(&run, true), Phase::Stopping);
        assert_eq!(backup_phase(&run, false), Phase::Copying);
        run.staged = false;
        assert_eq!(backup_phase(&run, true), Phase::Stopping);
        assert_eq!(backup_phase(&run, false), Phase::Running);
    }

    #[test]
    fn readiness_precedes_completion_even_after_cancellation() {
        let mut work = Workload::from(wordpress_deployment().unwrap());
        let mut run = run();
        work.ready = false;
        assert_eq!(restored_phase(&work, &run, true), Phase::Restoring);
        work.ready = true;
        assert_eq!(restored_phase(&work, &run, true), Phase::Failed);
        assert_eq!(restored_phase(&work, &run, false), Phase::Running);
        run.result = Some(Phase::Succeeded);
        assert_eq!(restored_phase(&work, &run, false), Phase::Succeeded);
        work.replicas = 2;
        assert_eq!(restored_phase(&work, &run, false), Phase::Failed);
    }

    #[test]
    fn conditional_stop_and_recovery_match_only_the_original_owner() {
        let run = run();
        let mut d = wordpress_deployment().unwrap();
        let patch = scale_patch(&d.clone().into(), &run, true).unwrap();
        assert_eq!(patch["metadata"]["resourceVersion"], "9");
        assert_eq!(patch["metadata"]["annotations"][MARKER], "worker");
        assert_eq!(patch["spec"]["replicas"], 0);
        d.spec.replicas = Some(0);
        assert!(scale_patch(&d.clone().into(), &run, true).is_err());
        assert!(scale_patch(&d.clone().into(), &run, false).is_err());
        d.annotations_mut().insert(MARKER.into(), "someone".into());
        assert!(scale_patch(&d.clone().into(), &run, false).is_err());
        d.annotations_mut().insert(MARKER.into(), "worker".into());
        let patch = scale_patch(&d.clone().into(), &run, false).unwrap();
        assert_eq!(patch["spec"]["replicas"], 1);
        assert!(patch["metadata"]["annotations"][MARKER].is_null());
        d.spec.replicas = Some(3);
        assert_eq!(
            scale_patch(&d.clone().into(), &run, false).unwrap()["spec"]["replicas"],
            3
        );
        d.metadata.uid = Some("replacement".into());
        assert!(scale_patch(&d.clone().into(), &run, false).is_err());
    }

    #[test]
    fn deadlines_and_missing_workers_abort_even_after_status_roundtrip() {
        let run: Run = serde_json::from_value(serde_json::to_value(run()).unwrap()).unwrap();
        let mut p = Pod::default();
        assert!(!should_abort(&run, Some(&p), false, 299));
        assert!(should_abort(&run, Some(&p), false, 300));
        assert!(should_abort(&run, None, false, 1));
        assert!(should_abort(&run, Some(&p), true, 1));
        p.status = Some(serde_json::from_value(json!({"phase":"Failed"})).unwrap());
        assert!(should_abort(&run, Some(&p), false, 1));
    }
}
