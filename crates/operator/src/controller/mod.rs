pub mod jobs;
pub mod recovery;
mod scheduling;
mod startup;
mod worker_start;

use crate::{
    Settings, access,
    alert::{Alerts, Event},
    api::{BackupPlan, Operation, Phase, PlanStatus, Run},
    source::{Resolved, Workload, resolve},
};
use anyhow::{Context, Result, ensure};
use futures::StreamExt;
use jiff::Timestamp;
use jobs::{ACTION, GENERATION, OWNER};
use k8s_openapi::api::{batch::v1::CronJob, core::v1::Pod};
use kube::{
    Api, Client, ResourceExt,
    api::{DeleteParams, ListParams, Patch, PatchParams},
    runtime::{Controller, controller::Action, watcher},
};
use recovery::{
    Recovery, backup_phase, finished, init_done, matches_source, owns_stop, should_abort,
};
use serde_json::json;
use std::{sync::Arc, time::Duration};

const FINALIZER: &str = "kuberestic.io/restore-workload";
const QUICK: Action = Action::requeue(Duration::from_secs(2));
const IDLE: Action = Action::requeue(Duration::from_secs(15));

pub struct ContextData {
    settings: Arc<Settings>,
    client: Client,
    alerts: Alerts,
    worker_start_timeout: Duration,
}

/// Run the controller and admission webhook.
///
/// # Errors
/// Returns an error if client initialization or webhook serving fails.
pub async fn start(settings: Settings, self_signed: bool) -> Result<()> {
    let (alerts, worker_start_timeout) = match settings
        .validate()
        .and_then(|()| Ok((Alerts::from_env()?, worker_start::timeout()?)))
    {
        Ok(alerts) => alerts,
        Err(error) => {
            // A local invocation with invalid settings must never touch the user's current context.
            if let Ok(config) = kube::Config::incluster()
                && let Ok(client) = Client::try_from(config)
                && let Err(e) = ContextData::new(client, settings).recover_stops().await
            {
                eprintln!("startup recovery unavailable: {e:#}");
            }
            return Err(error);
        }
    };
    let client = Client::try_default().await?;
    let mut ctx = ContextData::new(client, settings);
    ctx.alerts = alerts;
    ctx.worker_start_timeout = worker_start_timeout;
    let manager =
        crate::tls::Manager::new(ctx.client.clone(), &ctx.settings.namespace, self_signed);
    let active = match ctx.initialize(&manager).await {
        Ok(active) => active,
        Err(error) => {
            if let Err(e) = ctx.recover_stops().await {
                eprintln!("startup recovery unavailable: {e:#}");
            }
            return Err(error);
        }
    };
    let webhook = crate::webhook::serve(ctx.client.clone(), ctx.settings.clone(), manager, active);
    let plans = Api::<BackupPlan>::all(ctx.client.clone());
    let controller = Controller::new(plans, watcher::Config::default())
        .shutdown_on_signal()
        .run(
            |p, c| async move { c.reconcile(&p).await.map_err(std::io::Error::other) },
            |_, _, _| QUICK,
            Arc::new(ctx),
        )
        .for_each(|event| async move {
            if let Err(e) = event {
                eprintln!("reconcile failed: {e:?}");
            }
        });
    tokio::select! {
        result = webhook => result,
        () = controller => Ok(()),
    }
}

fn copy_phase(run: &Run, pod: Option<&Pod>, cancel: bool, now: i64) -> Phase {
    if should_abort(run, pod, cancel, now) {
        Phase::Failed
    } else if pod.is_some_and(|p| init_done(p, "copy")) {
        Phase::Running
    } else {
        Phase::Copying
    }
}

fn mark_invalid(status: &mut PlanStatus, error: &anyhow::Error) -> Option<Event> {
    let previous = status.phase;
    status.phase = Phase::Invalid;
    status.message = jobs::validation_message(error);
    (previous != Phase::Invalid).then_some(Event::PlanInvalid)
}

fn needs_restore_alert(run: &Run, outcome: &Result<Phase>, now: i64) -> bool {
    run.next_restore_alert.is_none_or(|at| now >= at)
        && (outcome.is_err()
            || (run.deadline.is_some_and(|d| now >= d) && !matches!(outcome, Ok(Phase::Running))))
}

impl ContextData {
    #[must_use]
    pub fn new(client: Client, settings: Settings) -> Self {
        Self {
            client,
            settings: Arc::new(settings),
            alerts: Alerts::default(),
            worker_start_timeout: worker_start::DEFAULT_TIMEOUT,
        }
    }
    fn plans(&self, ns: &str) -> Api<BackupPlan> {
        Api::namespaced(self.client.clone(), ns)
    }
    fn pods(&self, ns: &str) -> Api<Pod> {
        Api::namespaced(self.client.clone(), ns)
    }
    async fn finalizer(&self, p: &BackupPlan, add: bool) -> Result<()> {
        let mut list = p.finalizers().to_vec();
        list.retain(|v| v != FINALIZER);
        if add {
            list.push(FINALIZER.into());
        }
        let patch = json!({"metadata":{"resourceVersion":p.resource_version(),"finalizers":list}});
        self.plans(&p.namespace().context("missing plan namespace")?)
            .patch(&p.name_any(), &PatchParams::default(), &Patch::Merge(patch))
            .await?;
        Ok(())
    }
    async fn save(&self, p: &BackupPlan, s: &PlanStatus) -> Result<()> {
        if p.status.as_ref() != Some(s) {
            let patch = json!({"metadata":{"resourceVersion":p.resource_version()},"status":s});
            self.plans(&p.namespace().context("missing plan namespace")?)
                .patch_status(&p.name_any(), &PatchParams::default(), &Patch::Merge(patch))
                .await?;
        }
        Ok(())
    }
    async fn sync(&self, p: &BackupPlan, source: Option<&Resolved>) -> Result<Vec<CronJob>> {
        let api: Api<CronJob> = Api::namespaced(
            self.client.clone(),
            &p.namespace().context("missing namespace")?,
        );
        let mut schedules = Vec::new();
        let mut existing = api
            .list(
                &ListParams::default()
                    .labels(&format!("{OWNER}={}", p.uid().context("missing plan UID")?)),
            )
            .await?
            .items;
        if let Some(source) = source {
            let desired = jobs::schedules(&self.settings, p, source)?;
            if p.status.as_ref().is_none_or(|status| {
                status.phase == Phase::Invalid
                    || Some(status.observed_generation) != p.metadata.generation
            }) || desired
                .iter()
                .any(|(name, _)| !existing.iter().any(|job| job.name_any() == *name))
            {
                jobs::preflight(&api, &desired).await?;
            }
            for (name, job) in desired {
                let applied = api
                    .patch(
                        &name,
                        &PatchParams::apply("kuberestic"),
                        &Patch::Apply(&job),
                    )
                    .await?;
                schedules.push(applied);
                existing.retain(|j| j.name_any() != name);
            }
        }
        for job in existing {
            api.delete(&job.name_any(), &DeleteParams::background())
                .await?;
        }
        Ok(schedules)
    }

    async fn validate_and_sync(&self, p: &BackupPlan) -> Result<(Resolved, Vec<CronJob>)> {
        let mount = resolve(&self.client, &self.settings, p).await?;
        if let Some(missing) = access::preflight(&self.client, &self.settings, p).await? {
            let ns = p.namespace().context("missing namespace")?;
            let desired = jobs::schedules(&self.settings, p, &mount)?;
            jobs::preflight(&Api::namespaced(self.client.clone(), &ns), &desired).await?;
            missing.apply().await?;
            access::verify_provisioned(&self.client, &self.settings, p).await?;
        }
        let schedules = self.sync(p, Some(&mount)).await?;
        Ok((mount, schedules))
    }

    /// Refresh the plan from Kubernetes and reconcile it once.
    ///
    /// # Errors
    /// Returns an error if the plan lacks required metadata or an API operation fails.
    pub async fn reconcile(&self, cached: &BackupPlan) -> Result<Action> {
        let ns = cached.namespace().context("plan missing namespace")?;
        let Some(plan) = self.plans(&ns).get_opt(&cached.name_any()).await? else {
            return Ok(Action::await_change());
        };
        let p = &plan;
        let deleting = p.metadata.deletion_timestamp.is_some();
        if !p.finalizers().iter().any(|v| v == FINALIZER) {
            if !deleting {
                self.finalizer(p, true).await?;
            }
            return Ok(Action::await_change());
        }
        let mut s = p.status.clone().unwrap_or_default();
        if let Some(run) = s.active.take() {
            Box::pin(self.advance(p, &mut s, run)).await?;
            return Ok(QUICK);
        }
        if deleting {
            self.sync(p, None).await?;
            self.finalizer(p, false).await?;
            return Ok(Action::await_change());
        }
        let managed = self.settings.managed_namespaces.contains(&ns);
        if managed && !s.managed_worker {
            s.managed_worker = true;
            self.save(p, &s).await?;
            return Ok(QUICK);
        }
        let updated = s.observed_generation != p.metadata.generation.unwrap_or_default();
        s.observed_generation = p.metadata.generation.unwrap_or_default();
        let (mount, schedules) = match Box::pin(self.validate_and_sync(p)).await {
            Ok(v) => v,
            Err(e) => {
                let event = mark_invalid(&mut s, &e);
                self.save(p, &s).await?;
                if let Some(event) = event {
                    self.alerts.notify(p, event, "Check status.message");
                }
                // Invalid CronJobs need a spec change. Preserve previous schedules and their history.
                if matches!(e.downcast_ref::<kube::Error>(), Some(kube::Error::Api(response)) if response.code == 422)
                {
                    return Ok(IDLE);
                }
                // A transient API outage must not remove schedules or Job history.
                if e.is::<kube::Error>() {
                    return Err(e);
                }
                self.sync(p, None).await?;
                return Ok(IDLE);
            }
        };
        s.managed_worker = managed;
        if p.spec.suspend {
            s.phase = Phase::Suspended;
            s.message.clear();
        } else {
            if updated || matches!(s.phase, Phase::Invalid | Phase::Pending | Phase::Suspended) {
                s.phase = Phase::Ready;
                s.message.clear();
            }
            let selector = format!("{OWNER}={}", p.uid().context("missing plan UID")?);
            let mut pods = self
                .pods(&ns)
                .list(&ListParams::default().labels(&selector))
                .await?
                .items;
            let account = access::identity(&self.settings, p)?;
            pods.retain(|pod| {
                pod.spec
                    .as_ref()
                    .and_then(|s| s.service_account_name.as_ref())
                    == Some(&account)
            });
            worker_start::retain_history(&mut s, &pods);
            if let Some(event) = self.check_starts(p, &mut s, &schedules, &pods).await? {
                self.save(p, &s).await?;
                self.alerts.notify(p, event, "Worker start timeout");
                return Ok(QUICK);
            }
            if let Some(event) = Self::select_worker(p, &mut s, &mount, &mut pods)? {
                self.save(p, &s).await?;
                self.alerts.notify(p, event, &s.message);
                return Ok(QUICK);
            }
        }
        self.save(p, &s).await?;
        Ok(if s.active.is_some() || s.phase == Phase::Pending {
            QUICK
        } else {
            IDLE
        })
    }

    fn select_worker(
        p: &BackupPlan,
        s: &mut PlanStatus,
        mount: &Resolved,
        pods: &mut Vec<Pod>,
    ) -> Result<Option<Event>> {
        let generation = s.observed_generation.to_string();
        pods.retain(|pod| {
            pod.labels().get(GENERATION) == Some(&generation)
                && pod
                    .metadata
                    .uid
                    .as_ref()
                    .is_some_and(|uid| !s.completed_pod_uids.contains(uid))
        });
        pods.sort_by_key(|pod| pod.metadata.creation_timestamp.clone());
        if let Some(pod) = pods.iter().find(|pod| {
            pod.status
                .as_ref()
                .and_then(|status| status.phase.as_deref())
                == Some("Failed")
        }) {
            let op = serde_json::from_value(json!(pod.labels().get(ACTION)))?;
            let uid = pod.uid().context("missing worker pod UID")?;
            s.completed_pod_uids.push(uid.clone());
            s.last_pod_uid = Some(uid);
            s.phase = worker_phase(Some(pod), op);
            s.message = format!(
                "{} pod {}: {:?} before worker selection",
                op.name(),
                pod.name_any(),
                s.phase
            );
            s.message.push_str(&failure_detail(pod));
            let event = if s.phase == Phase::Warning {
                Event::BackupWarning
            } else {
                Event::failure(op)
            };
            return Ok(Some(event));
        }
        if let Some(pod) = pods
            .iter()
            .find(|pod| !finished(pod) && worker_start::started(pod))
        {
            let operation: Operation = serde_json::from_value(json!(pod.labels().get(ACTION)))?;
            ensure!(
                operation != Operation::Backup || matches_source(pod, p, mount),
                "outdated worker source"
            );
            s.active = Some(Run {
                operation,
                pod: pod.name_any(),
                pod_uid: pod.uid().context("missing worker pod UID")?,
                workload: if operation == Operation::Backup {
                    mount.target()?
                } else {
                    None
                },
                staged: operation == Operation::Backup && p.spec.strategy.staging.is_some(),
                result: None,
                deadline: None,
                aborted: false,
                next_restore_alert: None,
            });
            s.phase = Phase::Pending;
            s.message = scheduling::blocker(pod).unwrap_or_default();
        } else if let Some(pod) = pods.iter().find(|pod| !finished(pod)) {
            s.phase = Phase::Pending;
            s.message = scheduling::blocker(pod).unwrap_or_else(|| {
                format!(
                    "Waiting for worker Pod {} to start. Check Pod events.",
                    pod.name_any()
                )
            });
        }
        Ok(None)
    }
    async fn validated_source(&self, plan: &BackupPlan) -> Result<Resolved> {
        access::verify(&self.client, &self.settings, plan).await?;
        resolve(&self.client, &self.settings, plan).await
    }

    async fn drive_stop(
        &self,
        p: &BackupPlan,
        run: &mut Run,
        phase: Phase,
        pod: Option<&Pod>,
        cancel: bool,
        now: i64,
    ) -> Result<Phase> {
        let ns = p.namespace().context("missing namespace")?;
        let target = run.workload.as_ref().context("missing recovery target")?;
        let Some(work) = Workload::load(&self.client, &ns, target.kind, &target.name).await? else {
            return Ok(Phase::Failed);
        };
        if phase == Phase::Stopping
            && !owns_stop(&work, run)
            && !should_abort(run, pod, cancel, now)
        {
            let fresh = self.validated_source(p).await?;
            ensure!(
                fresh.target()? == run.workload
                    && fresh.workload.as_ref().is_some_and(
                        |w| w.metadata.resource_version == work.metadata.resource_version
                    )
                    && pod.is_some_and(|worker| matches_source(worker, p, &fresh)),
                "target changed before scale down"
            );
        }
        Recovery {
            client: &self.client,
            namespace: &ns,
            work: &work,
        }
        .advance(run, phase, pod, cancel, now)
        .await
    }

    async fn hook_ready(&self, plan: &BackupPlan, pod: &Pod) -> Result<Phase> {
        let Some(hook) = &plan.spec.hooks.pre_backup else {
            return Ok(Phase::Ready);
        };
        let states = pod
            .status
            .as_ref()
            .and_then(|s| s.init_container_statuses.as_deref())
            .unwrap_or_default();
        let terminated = |name: &str| {
            states
                .iter()
                .find(|s| s.name == name)
                .and_then(|s| s.state.as_ref()?.terminated.as_ref())
        };
        let start = terminated("validate")
            .and_then(|t| t.finished_at.as_ref())
            .context("missing validation timestamp")?;
        let end = terminated("pre-backup")
            .and_then(|t| t.finished_at.as_ref())
            .map_or_else(k8s_openapi::jiff::Timestamp::now, |t| t.0);
        if Duration::try_from(end.duration_since(start.0)).unwrap_or_default() >= hook.timeout()? {
            self.cancel_hook(plan, pod).await?;
            return Ok(Phase::Failed);
        }
        Ok(if init_done(pod, "pre-backup") {
            Phase::Ready
        } else {
            Phase::Pending
        })
    }

    async fn worker_authorized(
        &self,
        plan: &BackupPlan,
        status: &PlanStatus,
        run: &Run,
        pod: Option<&Pod>,
    ) -> bool {
        if status.phase == Phase::Restoring || run.aborted {
            return true;
        }
        let Ok(account) = access::identity(&self.settings, plan) else {
            return false;
        };
        if pod.is_some_and(|worker| {
            worker
                .spec
                .as_ref()
                .and_then(|s| s.service_account_name.as_ref())
                != Some(&account)
        }) {
            return false;
        }
        if status.managed_worker
            && let Err(error) = access::verify(&self.client, &self.settings, plan).await
        {
            eprintln!("worker access lost for {}: {error:#}", plan.name_any());
            return false;
        }
        true
    }

    async fn advance(&self, p: &BackupPlan, s: &mut PlanStatus, mut run: Run) -> Result<()> {
        let now = Timestamp::now().as_second();
        let pod = self
            .pods(&p.namespace().context("missing namespace")?)
            .get_opt(&run.pod)
            .await?
            .filter(|pod| pod.uid().as_ref() == Some(&run.pod_uid));
        let cancel = p.metadata.deletion_timestamp.is_some()
            || p.spec.suspend
            || p.metadata.generation != Some(s.observed_generation)
            || !self.worker_authorized(p, s, &run, pod.as_ref()).await;
        let old = s.phase;
        if matches!(old, Phase::Pending | Phase::Running) {
            s.message = pod
                .as_ref()
                .and_then(scheduling::blocker)
                .unwrap_or_default();
        }
        let mut hook_timeout = false;
        let mut restore_alert = false;
        let next = match old {
            Phase::Pending => {
                if should_abort(&run, pod.as_ref(), cancel, now) {
                    if cancel
                        && let Some(worker) = &pod
                        && hook_pending(worker)
                    {
                        self.cancel_hook(p, worker).await?;
                    }
                    Phase::Failed
                } else if run.operation != Operation::Backup {
                    Phase::Running
                } else if !pod.as_ref().is_some_and(|pod| init_done(pod, "validate")) {
                    Phase::Pending
                } else if let Some(worker) = &pod
                    && let phase = self.hook_ready(p, worker).await?
                    && phase != Phase::Ready
                {
                    hook_timeout = phase == Phase::Failed;
                    phase
                } else {
                    match self.validated_source(p).await {
                        Ok(fresh)
                            if fresh.target()? == run.workload
                                && pod
                                    .as_ref()
                                    .is_some_and(|worker| matches_source(worker, p, &fresh)) =>
                        {
                            if let Some(limit) = p.spec.strategy.downtime()? {
                                run.deadline = Some(now + i64::try_from(limit.as_secs())?);
                            }
                            backup_phase(&run, run.deadline.is_some())
                        }
                        _ => Phase::Failed,
                    }
                }
            }
            Phase::Copying if run.workload.is_none() => copy_phase(&run, pod.as_ref(), cancel, now),
            Phase::Running if run.workload.is_none() || run.staged => {
                worker_phase(pod.as_ref(), run.operation)
            }
            Phase::Stopping | Phase::Copying | Phase::Restoring | Phase::Running => {
                let outcome = self
                    .drive_stop(p, &mut run, old, pod.as_ref(), cancel, now)
                    .await;
                if needs_restore_alert(&run, &outcome, now) {
                    restore_alert = true;
                    run.next_restore_alert = Some(now + 1800);
                }
                match outcome {
                    Ok(phase) => phase,
                    Err(e) => {
                        s.message = e.to_string();
                        run.aborted = true;
                        old
                    }
                }
            }
            _ => anyhow::bail!("invalid active phase"),
        };
        s.phase = next;
        let event = record_outcome(s, run, pod.as_ref(), hook_timeout);
        self.save(p, s).await?;
        if restore_alert {
            self.alerts
                .notify(p, Event::RestoreFailed, "Check workload recovery");
        }
        if let Some(event) = event {
            self.alerts.notify(p, event, &s.message);
        }
        Ok(())
    }
}

fn record_outcome(
    s: &mut PlanStatus,
    run: Run,
    pod: Option<&Pod>,
    hook_timeout: bool,
) -> Option<Event> {
    let next = s.phase;
    let mut event = None;
    if matches!(next, Phase::Succeeded | Phase::Failed | Phase::Warning) {
        s.last_pod_uid = Some(run.pod_uid);
        s.message = format!("{} pod {}: {next:?}", run.operation.name(), run.pod);
        if hook_timeout {
            s.message.push_str(" (preBackup timeout)");
        }
        if next == Phase::Failed {
            if let Some(worker) = pod {
                s.message.push_str(&failure_detail(worker));
            } else {
                s.message.push_str(" (worker missing or replaced)");
            }
            event = Some(Event::failure(run.operation));
        } else if next == Phase::Warning {
            event = Some(Event::BackupWarning);
        } else if run.operation == Operation::Backup {
            s.last_backup_time = Some(Timestamp::now().to_string());
            event = Some(Event::BackupSucceeded);
        }
    } else {
        s.active = Some(run);
    }
    event
}

// Never forward raw worker logs, termination messages or API errors to Telegram.
fn failure_detail(pod: &Pod) -> String {
    if let Some(status) = &pod.status {
        for container in status
            .init_container_statuses
            .iter()
            .chain(status.container_statuses.iter())
            .flatten()
        {
            if let Some(exit) = container.state.as_ref().and_then(|s| s.terminated.as_ref())
                && exit.exit_code != 0
            {
                if container.name == "backup" && exit.exit_code == crate::worker::RETENTION_FAILED {
                    return " (snapshot created, retention failed)".into();
                }
                return format!(" ({} exited {})", container.name, exit.exit_code);
            }
        }
    }
    String::new()
}

fn hook_pending(worker: &Pod) -> bool {
    init_done(worker, "validate")
        && !init_done(worker, "pre-backup")
        && worker
            .spec
            .as_ref()
            .and_then(|s| s.init_containers.as_ref())
            .is_some_and(|steps| steps.iter().any(|step| step.name == "pre-backup"))
}

pub fn worker_phase(pod: Option<&Pod>, operation: Operation) -> Phase {
    let Some(pod) = pod else {
        return Phase::Failed;
    };
    if !finished(pod) {
        return Phase::Running;
    }
    let Some(status) = &pod.status else {
        return Phase::Failed;
    };
    if status.phase.as_deref() == Some("Succeeded") {
        return Phase::Succeeded;
    }
    if operation == Operation::Backup
        && status.container_statuses.iter().flatten().any(|c| {
            c.state
                .as_ref()
                .and_then(|s| s.terminated.as_ref())
                .is_some_and(|t| t.exit_code == 3)
        })
    {
        return Phase::Warning;
    }
    Phase::Failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::run;

    #[test]
    fn invalid_alert_fires_once_per_invalid_period() {
        let mut status = PlanStatus::default();
        let error = anyhow::anyhow!("missing source");
        assert_eq!(mark_invalid(&mut status, &error), Some(Event::PlanInvalid));
        assert_eq!(status.phase, Phase::Invalid);
        let mut reloaded: PlanStatus = serde_json::from_value(json!(status)).unwrap();
        assert_eq!(
            mark_invalid(&mut reloaded, &anyhow::anyhow!("missing worker")),
            None
        );
        assert_eq!(reloaded.message, "missing worker");
        reloaded.phase = Phase::Ready;
        assert_eq!(
            mark_invalid(&mut reloaded, &error),
            Some(Event::PlanInvalid)
        );
    }

    #[test]
    fn cancellation_wins_over_copy_completion() {
        let mut run = run();
        run.workload = None;
        run.deadline = None;
        let pod: Pod = serde_json::from_value(json!({
            "metadata": {},
            "status": {
                "initContainerStatuses": [{
                    "name": "copy",
                    "image": "worker",
                    "imageID": "worker",
                    "ready": false,
                    "restartCount": 0,
                    "state": { "terminated": { "exitCode": 0 } }
                }]
            }
        }))
        .unwrap();
        assert_eq!(copy_phase(&run, Some(&pod), false, 0), Phase::Running);
        assert_eq!(copy_phase(&run, Some(&pod), true, 0), Phase::Failed);
    }

    #[test]
    fn repeat_unresolved_restore_alerts_after_thirty_minutes() {
        let mut run = run();
        let error = Err(anyhow::anyhow!("patch failed"));
        assert!(needs_restore_alert(&run, &error, 299));
        assert!(!needs_restore_alert(&run, &Ok(Phase::Restoring), 299));
        assert!(needs_restore_alert(&run, &Ok(Phase::Restoring), 300));
        assert!(!needs_restore_alert(&run, &Ok(Phase::Running), 300));
        run.next_restore_alert = Some(2100);
        let run: Run = serde_json::from_value(json!(run)).unwrap();
        assert!(!needs_restore_alert(&run, &error, 2099));
        assert!(needs_restore_alert(&run, &Ok(Phase::Restoring), 2100));
        assert!(!needs_restore_alert(&run, &Ok(Phase::Running), 2100));
    }

    #[test]
    fn report_only_safe_failure_details() {
        let mut pod: Pod = serde_json::from_value(json!({
            "metadata": {},
            "status": {"containerStatuses": [{
                "name":"backup", "image":"worker", "imageID":"worker", "ready":false, "restartCount":0,
                "state":{"terminated":{"exitCode":crate::worker::RETENTION_FAILED,"message":"private"}}
            }]}
        })).unwrap();
        assert_eq!(
            failure_detail(&pod),
            " (snapshot created, retention failed)"
        );
        pod.status
            .as_mut()
            .unwrap()
            .container_statuses
            .as_mut()
            .unwrap()[0]
            .name = "pre-backup".into();
        assert_eq!(failure_detail(&pod), " (pre-backup exited 90)");
    }

    #[test]
    fn exit_three_is_a_warning_only_for_backups() {
        let pod: Pod = serde_json::from_value(json!({
            "metadata": {"name": "worker"},
            "spec": {"containers": [{"name": "worker", "image": "worker"}]},
            "status": {
                "phase": "Failed",
                "containerStatuses": [{
                    "name": "worker",
                    "image": "worker",
                    "imageID": "worker",
                    "ready": false,
                    "restartCount": 0,
                    "state": {"terminated": {"exitCode": 3}}
                }]
            }
        }))
        .unwrap();
        assert_eq!(worker_phase(Some(&pod), Operation::Backup), Phase::Warning);
        assert_eq!(worker_phase(Some(&pod), Operation::Prune), Phase::Failed);
        assert_eq!(worker_phase(None, Operation::Backup), Phase::Failed);
    }
}
