use crate::fixture::Fixture;
use k8s_openapi::api::core::v1::ServiceAccount;
use kube::{Api, api::DeleteParams};
use serde_json::json;

#[tokio::test]
async fn missing_worker_is_rejected_without_recreating_it() {
    let fixture = Fixture::start().await;
    let accounts = Api::<ServiceAccount>::namespaced(fixture.client.clone(), "demo");
    accounts
        .delete("kuberestic-worker", &DeleteParams::default())
        .await
        .unwrap();
    let status = fixture.initialize().await.status.unwrap();
    assert_eq!(json!(status.phase), "Invalid");
    assert!(status.message.contains("missing ServiceAccount"));
    assert!(
        accounts
            .get_opt("kuberestic-worker")
            .await
            .unwrap()
            .is_none()
    );
    assert!(fixture.schedules().await.is_empty());
}
