use crate::cluster::Cluster;
use serde_json::json;

#[tokio::test]
async fn stale_worker_account_cannot_start_or_stop_a_workload() {
    let mut state = Cluster::new();
    state.reconcile().await;
    state.reconcile().await;
    state.start_worker();
    state.worker["spec"]["serviceAccountName"] = json!("stale");
    state.reconcile().await;
    assert!(state.plan["status"]["active"].is_null());
    assert_eq!(state.app["spec"]["replicas"], 1);

    let mut state = Cluster::new();
    state.validated_worker().await;
    state.worker["spec"]["serviceAccountName"] = json!("stale");
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    assert_eq!(state.phase(), "Failed");
}

#[tokio::test]
async fn early_worker_failures_survive_restarts_without_replaying_history() {
    let mut state = Cluster::new();
    state.reconcile().await;
    state.reconcile().await;
    state.start_worker();
    state.worker["status"] = json!({"phase": "Failed", "reason": "Evicted"});
    state.reconcile().await;
    assert_eq!(state.phase(), "Failed");
    assert_eq!(state.plan["status"]["lastPodUid"], "test-pod");
    assert!(state.plan["status"]["active"].is_null());
    assert_eq!(state.app["spec"]["replicas"], 1);

    state.app_pods.push(state.worker.clone());
    state.worker["metadata"]["name"] = json!("second");
    state.worker["metadata"]["uid"] = json!("second-uid");
    state.reconcile().await;
    assert_eq!(state.plan["status"]["lastPodUid"], "second-uid");
    let status = state.plan["status"].clone();
    state.reconcile().await;
    assert_eq!(state.plan["status"], status);
    state.app_pods.clear();
    state.reconcile().await;
    assert_eq!(
        state.plan["status"]["completedPodUids"],
        json!(["second-uid"])
    );
}

#[tokio::test]
async fn scale_down_requires_a_successful_hook_within_its_deadline() {
    for (exit, elapsed, expected) in [(0, 59, "Stopping"), (1, 1, "Failed"), (0, 60, "Failed")] {
        let mut state = Cluster::new();
        state.plan["spec"]["hooks"] =
            json!({"preBackup":{"image":"busybox:1.38.0","command":["true"]}});
        state.reconcile().await;
        state.reconcile().await;
        state.start_worker();
        state.reconcile().await;
        state.complete("validate", 0);
        let start = k8s_openapi::jiff::Timestamp::now();
        state.worker["status"]["initContainerStatuses"][0]["state"]["terminated"]["finishedAt"] =
            json!(start.to_string());
        state.reconcile().await;
        assert_eq!(state.phase(), "Pending");
        assert_eq!(state.app["spec"]["replicas"], 1);
        state.complete("pre-backup", exit);
        let end = start
            .checked_add(std::time::Duration::from_secs(elapsed))
            .unwrap();
        state.worker["status"]["initContainerStatuses"][1]["state"]["terminated"]["finishedAt"] =
            json!(end.to_string());
        state.reconcile().await;
        assert_eq!(state.phase(), expected);
        assert_eq!(state.app["spec"]["replicas"], 1);
    }
}

async fn stopping() -> Cluster {
    let mut state = Cluster::new();
    state.reconcile().await;
    state.reconcile().await;
    assert_eq!(state.jobs.len(), 1);
    state.start_worker();
    state.reconcile().await;
    assert_eq!(state.phase(), "Pending");
    state.complete("validate", 0);
    state.reconcile().await;
    assert_eq!(state.phase(), "Stopping");
    assert_eq!(state.app["spec"]["replicas"], 1);
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 0);
    state.add_app_pod();
    state.reconcile().await;
    assert_eq!(state.phase(), "Stopping");
    state
}

async fn copying() -> Cluster {
    let mut state = stopping().await;
    state.app_pods.clear();
    state.reconcile().await;
    assert_eq!(state.phase(), "Copying");
    state
}

#[tokio::test]
async fn worker_loss_waits_for_the_terminating_app_pod_before_scale_up() {
    let mut state = stopping().await;
    state.app_pods[0]["metadata"]["deletionTimestamp"] = json!("2026-11-11T00:00:00Z");
    state.app_pods[0]["metadata"]["finalizers"] = json!(["example.com/drain"]);
    state.worker = serde_json::Value::Null;
    for _ in 0..2 {
        state.reconcile().await;
        assert_eq!(state.app["spec"]["replicas"], 0);
        assert_eq!(
            state.app["metadata"]["annotations"][kuberestic_operator::MARKER],
            "test-pod"
        );
        assert_eq!(state.plan["status"]["active"]["aborted"], true);
    }
    state.app_pods.clear();
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    assert!(state.app["metadata"]["annotations"][kuberestic_operator::MARKER].is_null());
    state.app["status"]["observedGeneration"] = state.app["metadata"]["generation"].clone();
    state.reconcile().await;
    assert_eq!(state.phase(), "Failed");
}

#[tokio::test]
async fn backup_waits_for_restored_readiness_and_only_then_marks_success() {
    let mut state = copying().await;
    state.complete("copy", 0);
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    state.reconcile().await;
    assert_eq!(state.phase(), "Restoring");
    state.app["status"]["observedGeneration"] = json!(6);
    state.reconcile().await;
    assert_eq!(state.phase(), "Running");
    assert!(state.plan["status"]["lastBackupTime"].is_null());
    state.worker["status"]["phase"] = json!("Succeeded");
    state.reconcile().await;
    assert_eq!(state.phase(), "Succeeded");
    assert!(state.plan["status"]["lastBackupTime"].is_string());
}

#[tokio::test]
async fn copy_failure_or_deadline_restores_and_never_grants_upload() {
    for (timeout, copy_result) in [(true, None), (true, Some(0)), (false, Some(1))] {
        let mut state = copying().await;
        if timeout {
            state.plan["status"]["active"]["deadline"] = json!(1);
        }
        if let Some(exit) = copy_result {
            state.complete("copy", exit);
        }
        state.reconcile().await;
        assert_eq!(state.app["spec"]["replicas"], 1);
        state.app["status"]["observedGeneration"] = json!(6);
        state.reconcile().await;
        assert_eq!(state.phase(), "Failed");
    }
}

#[tokio::test]
async fn replacing_worker_with_same_name_cannot_take_over_copy() {
    let mut state = copying().await;
    state.worker["metadata"]["uid"] = json!("replacement-pod");
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    assert_eq!(state.plan["status"]["active"]["aborted"], true);
}

#[tokio::test]
async fn failing_validation_never_stops_the_application() {
    let mut state = Cluster::new();
    state.reconcile().await;
    state.reconcile().await;
    state.start_worker();
    state.reconcile().await;
    state.complete("validate", 1);
    state.reconcile().await;
    assert_eq!(state.phase(), "Failed");
    assert_eq!(state.app["metadata"]["generation"], 4);
    assert_eq!(state.app["spec"]["replicas"], 1);
}

#[tokio::test]
async fn edited_source_does_not_redirect_recovery_to_another_deployment() {
    let mut state = copying().await;
    state.plan["metadata"]["generation"] = json!(4);
    state.plan["spec"]["strategy"]["quiesce"]["scaleDown"]["name"] = json!("different");
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    assert_eq!(state.plan["status"]["active"]["aborted"], true);
}

#[tokio::test]
async fn deletion_restores_before_removing_schedules_and_finalizer() {
    let mut state = copying().await;
    state.plan["metadata"]["deletionTimestamp"] = json!("2026-11-11T00:00:00Z");
    state.reconcile().await;
    assert_eq!(state.phase(), "Restoring");
    assert_eq!(state.app["spec"]["replicas"], 1);
    assert_eq!(
        state.plan["metadata"]["finalizers"],
        json!(["kuberestic.io/restore-workload"])
    );
    state.app["status"]["observedGeneration"] = json!(6);
    state.reconcile().await;
    state.reconcile().await;
    assert_eq!(state.jobs, Vec::<serde_json::Value>::new());
    assert!(state.plan.is_null());
}

#[tokio::test]
async fn startup_failure_restores_only_the_owned_stop_and_revokes_copy() {
    use k8s_openapi::api::apps::v1::Deployment;
    use kube::Api;
    use kuberestic_operator::{BackupPlan, ContextData, MARKER, fixtures::settings};
    for (owned, draining) in [(true, false), (false, false), (true, true)] {
        let mut state = if draining {
            stopping().await
        } else {
            copying().await
        };
        if !owned {
            state.app["metadata"]["annotations"][MARKER] = json!("someone-else");
        }
        let client = state.client().await;
        let ctx = ContextData::new(client.clone(), settings());
        ctx.recover_stops().await.unwrap();
        let app = Api::<Deployment>::namespaced(client.clone(), "wordpress")
            .get("wordpress")
            .await
            .unwrap();
        let plan = Api::<BackupPlan>::namespaced(client, "wordpress")
            .get("wordpress")
            .await
            .unwrap();
        assert_eq!(app.spec.replicas, Some(i32::from(owned && !draining)));
        assert_eq!(plan.status.unwrap().active.unwrap().aborted, owned);
    }
}
