use super::stateful;
use crate::cluster::Cluster;
use http::Request;
use kuberestic_operator::{admission_router, fixtures::settings};
use serde_json::{Value, json};
use std::sync::Arc;

async fn admit(state: &Cluster, operation: &str) -> Value {
    use tower::ServiceExt;
    let review = json!({
        "kind": "AdmissionReview",
        "apiVersion": "admission.k8s.io/v1",
        "request": {
            "uid": "review-1",
            "namespace": "wordpress",
            "operation": operation,
            "name": "wordpress",
            "userInfo": {},
            "kind": {
                "group": "kuberestic.io",
                "version": "v1alpha1",
                "kind": "BackupPlan"
            },
            "resource": {
                "group": "kuberestic.io",
                "version": "v1alpha1",
                "resource": "backupplans"
            },
            "object": state.plan
        }
    });
    let req = Request::post("/validate")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(review.to_string()))
        .unwrap();
    let res = admission_router(state.client().await, Arc::new(settings()))
        .oneshot(req)
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(res.into_body(), 65536).await.unwrap();
    let reply: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reply["apiVersion"], "admission.k8s.io/v1");
    assert_eq!(reply["kind"], "AdmissionReview");
    assert_eq!(reply["response"]["uid"], "review-1");
    reply["response"].clone()
}

#[tokio::test]
async fn admission_and_execution_reject_delete_on_scale() {
    let mut state = stateful();
    assert_eq!(admit(&state, "CREATE").await["allowed"], true);
    state.validated_worker().await;
    assert_eq!(state.phase(), "Stopping");
    state.app["spec"]["persistentVolumeClaimRetentionPolicy"] = json!({"whenScaled":"Delete"});
    for operation in ["CREATE", "UPDATE"] {
        let reply = admit(&state, operation).await;
        assert_eq!(reply["allowed"], false);
        assert!(
            reply["status"]["message"]
                .as_str()
                .unwrap()
                .contains("whenScaled")
        );
    }
    state.reconcile().await;
    state.reconcile().await;
    assert_eq!(state.app["spec"]["replicas"], 1);
    assert_eq!(state.phase(), "Failed");
}

#[tokio::test]
async fn missing_host_node_is_rejected() {
    let mut state = Cluster::new();
    state.plan["spec"]["source"]["hostPath"]["nodeName"] = json!("missing-node");
    let response = admit(&state, "CREATE").await;
    assert_eq!(response["allowed"], false);
    assert!(
        response["status"]["message"]
            .as_str()
            .unwrap()
            .contains("missing-node")
    );
}
