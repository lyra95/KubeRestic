use crate::fixture::{Fixture, NAME};
use kube::{ResourceExt, api::DeleteParams};
use serde_json::json;

#[tokio::test]
async fn suspended_plan_creates_paused_schedules_without_changing_generation() {
    let fixture = Fixture::start().await;
    let plan = fixture.initialize().await;

    assert_eq!(
        plan.metadata.generation,
        fixture.created.metadata.generation
    );
    assert_eq!(json!(plan.status.unwrap().phase), "Suspended");
    assert_eq!(
        fixture.schedules().await,
        [
            ("backup".into(), Some(true)),
            ("check".into(), Some(true)),
            ("prune".into(), Some(true)),
        ]
    );
}

#[tokio::test]
async fn resuming_without_prune_activates_only_backup_and_check() {
    let fixture = Fixture::start().await;
    let suspended = fixture.initialize().await;

    fixture
        .patch(json!({"spec":{"suspend":false,"prune":null}}))
        .await
        .unwrap();
    let ready = fixture.reconcile().await;

    assert!(ready.metadata.generation.unwrap() > suspended.metadata.generation.unwrap());
    assert_eq!(json!(ready.status.unwrap().phase), "Ready");
    assert_eq!(
        fixture.schedules().await,
        [
            ("backup".into(), Some(false)),
            ("check".into(), Some(false)),
        ]
    );
}

#[tokio::test]
async fn finalizer_removes_schedules_before_plan_disappears() {
    let fixture = Fixture::start().await;
    let plan = fixture.initialize().await;
    assert_eq!(plan.finalizers(), ["kuberestic.io/restore-workload"]);
    assert_eq!(fixture.schedules().await.len(), 3);

    fixture
        .plans
        .delete(NAME, &DeleteParams::default())
        .await
        .unwrap();
    let deleting = fixture.plans.get(NAME).await.unwrap();
    assert!(deleting.metadata.deletion_timestamp.is_some());
    fixture.controller.reconcile(&deleting).await.unwrap();

    assert_eq!(fixture.schedules().await, Vec::new());
    assert!(fixture.plans.get_opt(NAME).await.unwrap().is_none());
}

#[tokio::test]
async fn invalid_maintenance_cron_leaves_no_partial_schedules() {
    let fixture = Fixture::start().await;
    fixture
        .patch(json!({"spec":{"prune":{"schedule":"0 25 * * *"}}}))
        .await
        .unwrap();
    let status = fixture.initialize().await.status.unwrap();
    assert_eq!(json!(status.phase), "Invalid");
    assert!(status.message.contains("prune"), "{}", status.message);
    assert!(
        status.message.contains("spec.schedule"),
        "{}",
        status.message
    );
    assert!(!status.message.contains("Status {"), "{}", status.message);
    assert!(fixture.schedules().await.is_empty());
}
