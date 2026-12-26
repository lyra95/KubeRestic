use crate::fixture::{Fixture, NAME};
use k8s_openapi::api::{batch::v1::CronJob, core::v1::ServiceAccount, rbac::v1::RoleBinding};
use kube::{
    Api, ResourceExt,
    api::{DeleteParams, ListParams, PostParams},
};
use kuberestic::{ContextData, fixtures::settings};
use serde_json::json;

const ACCOUNT: &str = "kuberestic-worker.maintenance";

async fn managed_fixture() -> Fixture {
    let mut fixture = Fixture::start().await;
    let mut config = settings();
    config.managed_namespaces.insert("demo".into());
    fixture.controller = ContextData::new(fixture.client.clone(), config);
    let marked = fixture.initialize().await;
    assert!(marked.status.unwrap().managed_worker);
    assert!(fixture.schedules().await.is_empty());
    fixture
}

#[tokio::test]
async fn provision_repair_and_rollback_require_verified_access() {
    let mut fixture = managed_fixture().await;
    let accounts = Api::<ServiceAccount>::namespaced(fixture.client.clone(), "demo");
    let bindings = Api::<RoleBinding>::namespaced(fixture.client.clone(), "demo");
    let jobs = Api::<CronJob>::namespaced(fixture.client.clone(), "demo");
    let plan = fixture.reconcile().await;
    assert_eq!(json!(plan.status.as_ref().unwrap().phase), "Suspended");
    let account = accounts.get(ACCOUNT).await.unwrap();
    assert_eq!(account.automount_service_account_token, Some(false));
    assert_eq!(account.owner_references()[0].uid, plan.uid().unwrap());
    let binding = bindings.get(ACCOUNT).await.unwrap();
    assert_eq!(binding.owner_references(), account.owner_references());
    assert_eq!(binding.subjects.unwrap()[0].name, ACCOUNT);
    let schedules = jobs.list(&ListParams::default()).await.unwrap();
    assert_eq!(schedules.items.len(), 3);
    for job in schedules {
        assert_eq!(
            json!(job)["spec"]["jobTemplate"]["spec"]["template"]["spec"]["serviceAccountName"],
            ACCOUNT
        );
    }
    bindings
        .delete(ACCOUNT, &DeleteParams::default())
        .await
        .unwrap();
    fixture.reconcile().await;
    assert!(bindings.get(ACCOUNT).await.is_ok());
    assert_eq!(accounts.get(ACCOUNT).await.unwrap().uid(), account.uid());

    fixture.controller = ContextData::new(fixture.client.clone(), settings());
    let blocked = fixture.reconcile().await.status.unwrap();
    assert!(blocked.managed_worker);
    assert_eq!(json!(blocked.phase), "Invalid");
    assert!(
        fixture
            .schedules()
            .await
            .iter()
            .all(|(_, s)| *s == Some(true))
    );
    let mut config = settings();
    config.rollback_namespaces.insert("demo".into());
    fixture.controller = ContextData::new(fixture.client.clone(), config);
    let rolled_back = fixture.reconcile().await.status.unwrap();
    assert!(!rolled_back.managed_worker);
    assert_eq!(json!(rolled_back.phase), "Suspended");
}

#[tokio::test]
async fn foreign_account_is_never_adopted() {
    let fixture = managed_fixture().await;
    let accounts = Api::<ServiceAccount>::namespaced(fixture.client.clone(), "demo");
    let bindings = Api::<RoleBinding>::namespaced(fixture.client.clone(), "demo");
    let mut account = ServiceAccount::default();
    account.metadata.name = Some(ACCOUNT.into());
    let foreign = accounts
        .create(&PostParams::default(), &account)
        .await
        .unwrap();
    let invalid = fixture.reconcile().await;
    assert_eq!(invalid.name_any(), NAME);
    assert_eq!(json!(invalid.status.unwrap().phase), "Invalid");
    assert_eq!(accounts.get(ACCOUNT).await.unwrap(), foreign);
    assert!(bindings.get_opt(ACCOUNT).await.unwrap().is_none());
    assert!(fixture.schedules().await.is_empty());
}
