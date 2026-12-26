use super::{
    ContextData,
    jobs::{ACTION, OWNER},
    scheduling::blocker,
};
use crate::{
    alert::Event,
    api::{BackupPlan, Operation, Phase, PlanStatus},
};
use anyhow::{Context, Result, ensure};
use jiff::{SpanRelativeTo, fmt::friendly::SpanParser};
use k8s_openapi::api::{
    batch::v1::{CronJob, Job},
    core::v1::Pod,
};
use k8s_openapi::jiff::Timestamp;
use kube::{
    Api, ResourceExt,
    api::{DeleteParams, Preconditions},
};
use std::{env, time::Duration};

pub const DEFAULT_TIMEOUT: Duration = Duration::from_mins(10);

pub fn timeout() -> Result<Duration> {
    let value = match env::var("WORKER_START_TIMEOUT") {
        Ok(value) => value,
        Err(env::VarError::NotPresent) => return Ok(DEFAULT_TIMEOUT),
        Err(error) => return Err(error).context("invalid WORKER_START_TIMEOUT"),
    };
    let limit = SpanParser::new()
        .parse_span(&value)
        .and_then(|s| s.to_duration(SpanRelativeTo::days_are_24_hours()))
        .context("invalid WORKER_START_TIMEOUT")?;
    let duration = Duration::try_from(limit).context("negative WORKER_START_TIMEOUT")?;
    ensure!(
        duration >= Duration::from_secs(1),
        "WORKER_START_TIMEOUT must be at least one second"
    );
    Ok(duration)
}

// Keep completed workers out of selection until their Pods leave Job history.
pub(super) fn retain_history(status: &mut PlanStatus, pods: &[Pod]) {
    if let Some(uid) = &status.last_pod_uid
        && !status.completed_pod_uids.contains(uid)
    {
        status.completed_pod_uids.push(uid.clone());
    }
    status.completed_pod_uids.retain(|uid| {
        pods.iter()
            .any(|pod| pod.metadata.uid.as_ref() == Some(uid))
    });
}

// The validate container starts while Kubernetes still reports the Pod as Pending.
pub fn started(pod: &Pod) -> bool {
    let Some(status) = &pod.status else {
        return false;
    };
    status
        .init_container_statuses
        .iter()
        .chain(status.container_statuses.iter())
        .flatten()
        .any(|c| {
            matches!(
                c.name.as_str(),
                "validate" | "copy" | "backup" | "prune" | "check"
            ) && c
                .state
                .as_ref()
                .is_some_and(|s| s.running.is_some() || s.terminated.is_some())
        })
}

fn managed(job: &Job, schedule: &CronJob, uid: &str, plan_uid: &str, account: &str) -> bool {
    let Some(spec) = &job.spec else {
        return false;
    };
    job.metadata.uid.as_deref() == Some(uid)
        && job.metadata.deletion_timestamp.is_none()
        && job
            .owner_references()
            .iter()
            .find(|o| o.controller == Some(true))
            .is_some_and(|owner| {
                owner.kind == "CronJob"
                    && owner.name == schedule.name_any()
                    && Some(&owner.uid) == schedule.metadata.uid.as_ref()
            })
        && job
            .labels()
            .get(OWNER)
            .is_some_and(|owner| owner == plan_uid)
        && spec
            .template
            .spec
            .as_ref()
            .and_then(|s| s.service_account_name.as_deref())
            == Some(account)
        && !spec.suspend.unwrap_or(false)
        && job.status.as_ref().is_none_or(|s| {
            s.completion_time.is_none()
                && s.succeeded.unwrap_or(0) == 0
                && s.failed.unwrap_or(0) == 0
        })
}

fn overdue(job: &Job, now: Timestamp, limit: Duration) -> bool {
    job.metadata
        .creation_timestamp
        .as_ref()
        .is_some_and(|created| {
            Duration::try_from(now.duration_since(created.0)).is_ok_and(|elapsed| elapsed >= limit)
        })
}

impl ContextData {
    // Only delete scheduled Jobs whose live ownership chain leads back to this plan.
    pub(super) async fn cancel_hook(&self, plan: &BackupPlan, pod: &Pod) -> Result<()> {
        let Some(owner) = pod
            .owner_references()
            .iter()
            .find(|o| o.controller == Some(true) && o.kind == "Job")
        else {
            return Ok(());
        };
        let ns = plan.namespace().context("missing namespace")?;
        let uid = plan.uid().context("missing plan UID")?;
        let jobs = Api::<Job>::namespaced(self.client.clone(), &ns);
        let Some(job) = jobs.get_opt(&owner.name).await? else {
            return Ok(());
        };
        let schedules = Api::<CronJob>::namespaced(self.client.clone(), &ns)
            .list(&kube::api::ListParams::default().labels(&format!("{OWNER}={uid}")))
            .await?;
        let account = crate::access::active_identity(plan)?;
        if schedules
            .items
            .iter()
            .any(|schedule| managed(&job, schedule, &owner.uid, &uid, &account))
        {
            jobs.delete(
                &owner.name,
                &DeleteParams {
                    preconditions: Some(Preconditions {
                        uid: Some(owner.uid.clone()),
                        resource_version: job.resource_version(),
                    }),
                    ..DeleteParams::foreground()
                },
            )
            .await?;
        }
        Ok(())
    }

    // Follow live CronJob references in both directions. Labels alone never authorize deletion.
    pub(super) async fn check_starts(
        &self,
        plan: &BackupPlan,
        status: &mut PlanStatus,
        schedules: &[CronJob],
        pods: &[Pod],
    ) -> Result<Option<Event>> {
        let ns = plan.namespace().context("missing namespace")?;
        let account = crate::access::identity(&self.settings, plan)?;
        let plan_uid = plan.uid().context("missing plan UID")?;
        let jobs = Api::<Job>::namespaced(self.client.clone(), &ns);
        for schedule in schedules {
            for reference in schedule
                .status
                .as_ref()
                .and_then(|s| s.active.as_ref())
                .into_iter()
                .flatten()
            {
                let (Some(name), Some(uid)) = (&reference.name, &reference.uid) else {
                    continue;
                };
                let Some(job) = jobs.get_opt(name).await? else {
                    continue;
                };
                if !managed(&job, schedule, uid, &plan_uid, &account) {
                    continue;
                }
                let mut workers = pods.iter().filter(|p| {
                    p.owner_references()
                        .iter()
                        .find(|o| o.controller == Some(true))
                        .is_some_and(|o| o.kind == "Job" && &o.uid == uid)
                });
                if workers
                    .clone()
                    .any(|p| started(p) || super::recovery::finished(p))
                {
                    continue;
                }
                let pod = workers.next();
                if pod.is_none() && job.status.as_ref().and_then(|s| s.active).unwrap_or(0) > 0 {
                    continue;
                }
                let reason = pod.and_then(blocker).unwrap_or_else(|| {
                    format!(
                        "Check Job {name} events for Pod creation, scheduling and mount errors."
                    )
                });
                if overdue(&job, Timestamp::now(), self.worker_start_timeout) {
                    let op: Operation =
                        serde_json::from_value(serde_json::json!(schedule.labels().get(ACTION)))?;
                    let delete = DeleteParams {
                        preconditions: Some(Preconditions {
                            uid: Some(uid.clone()),
                            resource_version: job.resource_version(),
                        }),
                        ..DeleteParams::foreground()
                    };
                    jobs.delete(name, &delete).await?;
                    status.phase = Phase::Failed;
                    status.last_pod_uid = pod.and_then(ResourceExt::uid);
                    status.message = format!(
                        "Worker start timeout after {}s for Job {name}. {reason}",
                        self.worker_start_timeout.as_secs()
                    );
                    return Ok(Some(Event::failure(op)));
                }
                status.phase = Phase::Pending;
                status.message = reason;
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pending_pod_can_already_be_validating() {
        for (state, expected) in [
            (json!({"waiting":{"reason":"PodInitializing"}}), false),
            (json!({"running":{}}), true),
            (json!({"terminated":{"exitCode":0}}), true),
        ] {
            let pod = serde_json::from_value(json!({
                "status": {
                    "phase":"Pending",
                    "initContainerStatuses":[{"name":"validate","state":state}]
                }
            }))
            .unwrap();
            assert_eq!(started(&pod), expected);
        }
    }

    #[test]
    fn cleanup_requires_matching_ownership_and_an_unfinished_job() {
        let schedule = serde_json::from_value(json!({
            "metadata":{"name":"schedule","uid":"parent"}
        }))
        .unwrap();
        let mut job: Job = serde_json::from_value(json!({
            "metadata":{
                "uid":"child",
                "creationTimestamp":"2026-01-01T00:00:00Z",
                "labels":{(OWNER):"plan"},
                "ownerReferences":[{
                    "controller":true, "kind":"CronJob","apiVersion":"batch/v1",
                    "name":"schedule","uid":"parent"
                }]
            },
            "spec":{"template":{"spec":{"serviceAccountName":"worker"}}}
        }))
        .unwrap();
        assert!(managed(&job, &schedule, "child", "plan", "worker"));
        assert!(!managed(&job, &schedule, "other", "plan", "worker"));
        assert!(!managed(&job, &schedule, "child", "other", "worker"));
        assert!(!overdue(
            &job,
            "2026-01-01T00:09:59Z".parse().unwrap(),
            DEFAULT_TIMEOUT
        ));
        assert!(overdue(
            &job,
            "2026-01-01T00:10:00Z".parse().unwrap(),
            DEFAULT_TIMEOUT
        ));
        job.status = Some(serde_json::from_value(json!({"failed":1})).unwrap());
        assert!(!managed(&job, &schedule, "child", "plan", "worker"));
        job.status = None;
        job.metadata.owner_references = None;
        assert!(!managed(&job, &schedule, "child", "plan", "worker"));
    }
}
