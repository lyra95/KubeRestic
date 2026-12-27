use super::cluster::Cluster;
use kuberestic_operator::MARKER;
use serde_json::json;
use stateright::{Model, Property};
use std::fmt;
use tokio::runtime::{Builder, Runtime};

pub struct RecoveryModel(Runtime);

impl RecoveryModel {
    /// Create the runtime used to reconcile simulated Kubernetes events.
    ///
    /// # Errors
    /// Returns an error if Tokio cannot initialize its runtime.
    pub fn new() -> std::io::Result<Self> {
        Builder::new_current_thread().enable_all().build().map(Self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Reconcile,
    CrashAfterScale,
    CopySucceeded,
    CopyFailed,
    ReplaceWorker,
    DeletePlan,
    ExpireDeadline,
    WorkloadPodGone,
    WorkloadReady,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Snapshot {
    cluster: Cluster,
    copy_exit: Option<i32>,
    crashed: bool,
}

impl Snapshot {
    fn deleting(&self) -> bool {
        self.cluster.plan.is_null() || !self.cluster.plan["metadata"]["deletionTimestamp"].is_null()
    }

    fn released(&self) -> bool {
        self.cluster.app["spec"]["replicas"] == 1
            && self.cluster.app["metadata"]["annotations"][MARKER].is_null()
    }

    fn ready(&self) -> bool {
        self.released()
            && self.cluster.app["status"]["observedGeneration"]
                == self.cluster.app["metadata"]["generation"]
    }

    fn finalized(&self) -> bool {
        self.cluster.plan["metadata"]["finalizers"]
            .as_array()
            .is_none_or(Vec::is_empty)
    }
}

// Keep the explorer and counterexamples focused on the recovery protocol.
impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let c = &self.cluster;
        f.debug_struct("Snapshot")
            .field("phase", &c.phase())
            .field("replicas", &c.app["spec"]["replicas"])
            .field("owner", &c.app["metadata"]["annotations"][MARKER])
            .field("old_pod_present", &!c.app_pods.is_empty())
            .field("ready", &self.ready())
            .field("worker", &c.worker["metadata"]["uid"])
            .field("copy_exit", &self.copy_exit)
            .field("deadline", &c.plan["status"]["active"]["deadline"])
            .field("deleting", &self.deleting())
            .field("finalized", &self.finalized())
            .field("crashed", &self.crashed)
            .finish()
    }
}

impl Model for RecoveryModel {
    type State = Snapshot;
    type Action = Event;

    fn init_states(&self) -> Vec<Snapshot> {
        let mut cluster = Cluster::new();
        self.0.block_on(cluster.validated_worker());
        assert_eq!(cluster.phase(), "Stopping");
        // Collapse wall time to two values so replay yields identical states.
        cluster.plan["status"]["active"]["deadline"] = json!(i64::MAX);
        vec![Snapshot {
            cluster,
            copy_exit: None,
            crashed: false,
        }]
    }

    fn actions(&self, s: &Snapshot, actions: &mut Vec<Event>) {
        let c = &s.cluster;
        let phase = c.phase();
        if s.finalized() || phase == "Running" || (phase == "Failed" && !s.deleting()) {
            return;
        }
        actions.push(Event::Reconcile);
        if phase == "Failed" {
            return;
        }
        if !s.crashed {
            actions.push(Event::CrashAfterScale);
        }
        if !s.deleting() {
            actions.push(Event::DeletePlan);
        }
        if !c.app_pods.is_empty() {
            actions.push(Event::WorkloadPodGone);
        }
        if s.released() && !s.ready() {
            actions.push(Event::WorkloadReady);
        }
        if phase == "Stopping" || phase == "Copying" {
            if c.plan["status"]["active"]["deadline"] != 0 {
                actions.push(Event::ExpireDeadline);
            }
            if c.worker["metadata"]["uid"] == "test-pod" {
                actions.push(Event::ReplaceWorker);
                if phase == "Copying" && s.copy_exit.is_none() && !s.released() {
                    actions.extend([Event::CopySucceeded, Event::CopyFailed]);
                }
            }
        }
    }

    fn next_state(&self, s: &Snapshot, event: Event) -> Option<Snapshot> {
        let mut next = s.clone();
        let c = &mut next.cluster;
        match event {
            Event::Reconcile | Event::CrashAfterScale => {
                self.0.block_on(c.reconcile());
                // Reminder timing is covered separately. Keep the model free of wall-clock values.
                if c.plan["status"]["active"]["nextRestoreAlert"].is_number() {
                    c.plan["status"]["active"]["nextRestoreAlert"] = json!(i64::MAX);
                }
                // The previous replica still exists when the scale-down patch commits.
                if s.cluster.app["spec"]["replicas"] == 1 && c.app["spec"]["replicas"] == 0 {
                    c.add_app_pod();
                }
                if event == Event::CrashAfterScale {
                    if c.app == s.cluster.app {
                        return None;
                    }
                    // The workload patch committed, but the status write never reached the API.
                    c.plan.clone_from(&s.cluster.plan);
                    next.crashed = true;
                }
            }
            Event::DeletePlan => {
                c.plan["metadata"]["deletionTimestamp"] = json!("2026-11-11T00:00:00Z");
            }
            Event::ExpireDeadline => c.plan["status"]["active"]["deadline"] = json!(0),
            Event::ReplaceWorker => c.worker["metadata"]["uid"] = json!("replacement"),
            Event::WorkloadPodGone => c.app_pods.clear(),
            Event::WorkloadReady => {
                c.app["status"]["observedGeneration"] = c.app["metadata"]["generation"].clone();
            }
            Event::CopySucceeded | Event::CopyFailed => {
                let exit = i32::from(event == Event::CopyFailed);
                c.complete("copy", exit);
                next.copy_exit = Some(exit);
            }
        }
        (next != *s).then_some(next)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::eventually("finish recovery on every terminating path", |_, s| {
                s.released()
                    && (s.finalized()
                        || (!s.deleting()
                            && matches!(s.cluster.phase().as_str(), "Running" | "Failed")))
            }),
            Property::<Self>::always(
                "upload requires a successful copy and restored workload",
                |_, s| {
                    s.cluster.phase() != "Running"
                        || (s.copy_exit == Some(0)
                            && s.ready()
                            && !s.deleting()
                            && s.cluster.worker["metadata"]["uid"] == "test-pod")
                },
            ),
            Property::<Self>::always("no replacement while the old pod remains", |_, s| {
                s.cluster.app_pods.is_empty() || s.cluster.app["spec"]["replicas"] == 0
            }),
            Property::<Self>::always("release the stop before failure or finalization", |_, s| {
                !(s.finalized() || s.cluster.phase() == "Failed") || s.released()
            }),
            Property::<Self>::sometimes("upload is reachable after restart", |_, s| {
                s.crashed && s.cluster.phase() == "Running"
            }),
            Property::<Self>::sometimes("delete after a failed copy and restart", |_, s| {
                s.crashed && s.copy_exit == Some(1) && s.deleting() && s.finalized()
            }),
        ]
    }
}

#[test]
fn recovery_interleavings() {
    use stateright::Checker;
    let search = RecoveryModel::new().unwrap().checker().spawn_bfs().join();
    println!("Explored {} unique states", search.unique_state_count());
    search.assert_properties();
}
